//! The palette's one searchable index and how it turns into rows.
//!
//! [`Item`]s come from every source (actions, tabs, connections, tables,
//! recent queries, files; see `sources`). [`rows`] lays them out for a
//! scope and a query, as drawn on the phase 5b canvas:
//!
//! - nothing typed in All: the Recent view, each group capped at
//!   [`RECENT_CAP`] with a Show all link (the previous tab first);
//! - something typed in All: a Top hit, then groups in a fixed order
//!   (Tables, Tabs, Saved connections, Recent queries, Files, Actions);
//! - a scope (`>` `@` `#` `/` `!`): only its kind, grouped as that scope
//!   draws it; `?` lists the prefixes.
//!
//! A group whose rows all come from one connection names it once in its
//! header ("Tables · shop"); otherwise each row names its own. Plain data and
//! functions, free of UI, so the rules are tested on their own.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::{EntityId, SharedString};
use jnana_db::{Environment, ObjectKind, QueryKey};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::conns::{self, ConnGroup, ConnInfo};
use super::matcher::{self, Match};
use super::memory::Memory;

/// Rows per group in the Recent view.
pub const RECENT_CAP: usize = 3;
/// Rows per group once something is typed in All.
pub const TYPED_CAP: usize = 5;
/// Rows a scope lists at most; typing narrows the rest.
pub const SCOPE_CAP: usize = 200;

/// What the palette searches: everything, or one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    All,
    Actions,
    Tabs,
    /// `+`: open, saved and found connections (phase 11b).
    Connections,
    Tables,
    Files,
    Queries,
    /// `?`: the list of prefixes.
    Help,
}

impl Scope {
    /// The scope tabs, in the order Tab cycles them.
    pub const TABS: [Scope; 7] =
        [Scope::All, Scope::Actions, Scope::Tabs, Scope::Connections, Scope::Tables, Scope::Files, Scope::Queries];

    /// The prefix typed first to search only this kind.
    pub fn prefix(self) -> Option<char> {
        match self {
            Scope::All => None,
            Scope::Actions => Some('>'),
            Scope::Tabs => Some('@'),
            Scope::Connections => Some('+'),
            Scope::Tables => Some('#'),
            Scope::Files => Some('/'),
            Scope::Queries => Some('!'),
            Scope::Help => Some('?'),
        }
    }

    pub fn from_prefix(c: char) -> Option<Scope> {
        Scope::TABS.into_iter().chain([Scope::Help]).find(|s| s.prefix() == Some(c))
    }

    pub fn label(self) -> &'static str {
        match self {
            Scope::All => "All",
            Scope::Actions => "Actions",
            Scope::Tabs => "Tabs",
            Scope::Connections => "Connections",
            Scope::Tables => "Tables",
            Scope::Files => "Files",
            Scope::Queries => "Recent queries",
            Scope::Help => "Prefixes",
        }
    }

    /// What the `?` listing says the prefix searches.
    pub fn description(self) -> &'static str {
        match self {
            Scope::Actions => "commands and pane commands, with shortcuts",
            Scope::Tabs => "query tabs and connection tabs",
            Scope::Connections => "open, saved and found connections",
            Scope::Tables => "tables, views and functions in every open connection",
            Scope::Files => "saved .sql scripts",
            Scope::Queries => "from query history",
            Scope::All | Scope::Help => "",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Scope::All | Scope::Help => "Search actions, tabs, connections, tables, files and recent queries",
            Scope::Actions => "Search actions",
            Scope::Tabs => "Search query tabs and connection tabs",
            Scope::Connections => "Switch to or connect to a database…",
            Scope::Tables => "Search tables",
            Scope::Files => "Search files",
            Scope::Queries => "Search recent queries",
        }
    }

    /// The scope Tab (or ⇧Tab) moves to, wrapping around.
    pub fn step(self, forward: bool) -> Scope {
        let ix = Scope::TABS.iter().position(|s| *s == self).unwrap_or(0);
        let len = Scope::TABS.len();
        Scope::TABS[if forward { (ix + 1) % len } else { (ix + len - 1) % len }]
    }

    /// Whether the preview pane shows in this scope.
    pub fn has_preview(self) -> bool {
        !matches!(self, Scope::Actions | Scope::Help)
    }
}

/// What kind of thing an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Action,
    QueryTab,
    ConnTab,
    /// A connection in the `+` scope: open, saved or found.
    Conn,
    Table,
    Query,
    File,
    /// A connection's scratch file (or one kept from a deleted connection).
    Scratch,
}

impl Kind {
    pub fn scope(self) -> Scope {
        match self {
            Kind::Action => Scope::Actions,
            Kind::QueryTab | Kind::ConnTab => Scope::Tabs,
            Kind::Conn => Scope::Connections,
            Kind::Table => Scope::Tables,
            Kind::Query => Scope::Queries,
            Kind::File | Kind::Scratch => Scope::Files,
        }
    }
}

/// What picking an item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Index into the palette's command list.
    Command(usize),
    /// Bring a query tab forward.
    Tab { id: EntityId, connection: Uuid },
    /// Bring the connection's tab forward, opening it when needed.
    Connection(Uuid),
    Table { connection: Uuid, schema: SharedString, name: SharedString, object: ObjectKind, rows: Option<i64>, size: Option<i64> },
    /// A recent query: one per query in History (its latest text and run).
    Query {
        connection: Uuid,
        /// History's identity of the query (what Show history opens).
        key: QueryKey,
        sql: SharedString,
        /// The last run.
        at: chrono::DateTime<chrono::Local>,
        elapsed: Duration,
        summary: SharedString,
        ok: bool,
        /// Runs History keeps of it.
        runs: u64,
        /// The script file it ran from, if it ran from one.
        file: Option<QueryFile>,
    },
    File { path: PathBuf, connection: Uuid },
}

/// The script file a recent query ran from.
#[derive(Clone, Debug, PartialEq)]
pub struct QueryFile {
    pub path: PathBuf,
    /// Still there when the palette opened; a moved or deleted file sends
    /// the query to a new tab instead.
    pub exists: bool,
}

impl Target {
    /// A recent query's file, when it is still there to open.
    pub fn live_file(&self) -> Option<&std::path::Path> {
        match self {
            Target::Query { file: Some(QueryFile { path, exists: true }), .. } => Some(path),
            _ => None,
        }
    }
}

/// One searchable thing.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    /// What the palette remembers picks of this item by.
    pub key: String,
    /// The name shown and matched, on one line.
    pub label: SharedString,
    /// Tables: `schema.name`, matched when the query has a dot.
    pub qualified: Option<SharedString>,
    /// The muted text after the name, without the connection.
    pub detail: SharedString,
    /// A second line (recent queries), without the connection; empty for
    /// a one-line row.
    pub sub: SharedString,
    /// The second line is an error.
    pub bad: bool,
    /// Recent queries: the file it ran from, leading the second line
    /// ("reports/monthly.sql", or "monthly.sql — moved or deleted").
    pub file_note: SharedString,
    /// The muted column at the right.
    pub meta: SharedString,
    /// Words that find the item besides its name (not shown): an action's
    /// keywords.
    pub keywords: SharedString,
    /// The connection the row names (in its detail, or once in the group
    /// header); `None` for rows that are a connection themselves.
    pub connection: Option<Uuid>,
    pub conn_name: SharedString,
    /// Connection rows: the environment, for the dot in the `@` scope.
    pub env: Option<Environment>,
    /// SQL, set in the mono font.
    pub mono: bool,
    pub icon: AppIcon,
    /// Has a tab open (the dot after a table's name).
    pub open: bool,
    /// The tab you are on: "Open now", listed last.
    pub current: bool,
    /// The tab you were on before: first, and preselected.
    pub previous: bool,
    /// A favorite table.
    pub favorite: bool,
    /// Last picked in the palette (unix seconds), if ever.
    pub used: Option<i64>,
    /// Connections (`Kind::Conn`): its group, address and sign-in.
    pub conn: Option<ConnInfo>,
    /// The order when nothing is typed: lower first (tab visits, history
    /// time, file time, catalog order).
    pub rank: u32,
    pub target: Target,
}

impl Item {
    /// The row's detail, naming the connection unless the group header does.
    pub fn detail_text(&self, with_conn: bool) -> SharedString {
        // A two-line row names the connection on its second line (once).
        if !with_conn || self.conn_name.is_empty() || self.connection.is_none() || !self.sub.is_empty() {
            return self.detail.clone();
        }
        if self.detail.is_empty() {
            self.conn_name.clone()
        } else {
            format!("{} · {}", self.detail, self.conn_name).into()
        }
    }

    /// The second line, starting with the connection unless the group
    /// header names it.
    pub fn sub_text(&self, with_conn: bool) -> SharedString {
        if self.sub.is_empty() {
            return self.sub.clone();
        }
        let conn = with_conn && !self.conn_name.is_empty() && self.connection.is_some();
        let mut parts: Vec<&str> = Vec::with_capacity(3);
        if !self.file_note.is_empty() {
            parts.push(&self.file_note);
        }
        if conn {
            parts.push(&self.conn_name);
        }
        parts.push(&self.sub);
        parts.join(" · ").into()
    }

    /// The query matched against this item, `None` when it doesn't match.
    /// Words after the first may name what the row shows beside the name,
    /// its schema or folder and its connection: `jnana_sessions shop`.
    pub fn matches(&self, query: &str) -> Option<Match> {
        if let Some(m) = self.matches_name(query) {
            return Some(m);
        }
        // A connection answers to its group's name too (phase 11f): typing
        // "billing" lists the Billing group's connections, no hits on names.
        if let Some(folder) = self.conn.as_ref().and_then(|c| c.folder.as_deref())
            && let Some(m) = matcher::substring(query, folder).or_else(|| matcher::substring(query, &conns::folder_label(folder)))
        {
            return Some(Match { score: m.score / 2, hits: Vec::new() });
        }
        if self.kind == Kind::Query || !query.contains(' ') {
            return None;
        }
        let mut words = query.split_whitespace();
        let m = self.matches_name(words.next()?)?;
        let beside = |w: &str| {
            matcher::fuzzy(w, &self.detail).is_some()
                || matcher::fuzzy(w, &self.conn_name).is_some()
                || self.keywords.split(' ').any(|k| matcher::fuzzy(w, k).is_some())
        };
        words.all(beside).then_some(m)
    }

    /// The query matched against the shown name (a table's qualified name
    /// when it has a dot, a recent query's SQL as a substring).
    fn matches_name(&self, query: &str) -> Option<Match> {
        match self.kind {
            Kind::Query => matcher::substring(query, &self.label),
            Kind::Table if query.contains('.') => {
                let qualified = self.qualified.as_ref()?;
                let m = matcher::fuzzy(query, qualified)?;
                // Hits in the schema part are not on the shown name.
                let offset = qualified.chars().count() - self.label.chars().count();
                let hits = m.hits.iter().filter(|h| **h >= offset).map(|h| h - offset).collect();
                Some(Match { score: m.score, hits })
            }
            _ => matcher::fuzzy(query, &self.label),
        }
    }
}

/// One line of the result list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A group header: its label, the connection every row shares, and the
    /// Show all link (how many, and the scope it switches to).
    Header { label: SharedString, conn: Option<SharedString>, show_all: Option<(usize, Scope)> },
    /// The best match, larger, before the groups.
    Top { item: usize, hits: Vec<usize> },
    Item { item: usize, hits: Vec<usize>, with_conn: bool },
    /// A `?` row: Enter puts the prefix in the box.
    Prefix(Scope),
    /// A connections section's header ("Open", "Connections"): its label
    /// and, on the right, how many ("12 in 3 groups").
    Group { label: SharedString, meta: SharedString },
    /// One of the user's groups in the Connections scope (phase 11f): ←
    /// and → fold it, Enter on it too; nested ones read "prod / finance".
    Folder { path: SharedString, count: usize, folded: bool },
    /// The Connections scope's last row, "+ New connection…" (the action).
    NewConn { item: usize },
    /// "Showing 200 of 1,204 — keep typing to narrow".
    More { shown: usize, total: usize },
    /// A source with nothing in it yet: what it will hold, before the
    /// actions offered instead.
    Note { title: SharedString, help: SharedString },
    /// A line that tells, not acts: what to type elsewhere ("SHOW ALL
    /// prints every setting…"), with its muted detail.
    Hint { text: SharedString, meta: SharedString },
}

/// The Recent queries list's header, with the keys that open it: "Recent
/// queries · ⌘Y" (Ctrl+H off macOS; phase 7 decision 8, board 7.10).
pub fn recent_queries_label() -> String {
    format!("Recent queries · {}", chord_text(jnana_ui::actions::SHOW_HISTORY_KEYS))
}

/// A binding's keystroke as a label reads it: "cmd-y" is ⌘Y on macOS,
/// "ctrl-h" is Ctrl+H elsewhere.
pub fn chord_text(keys: &str) -> String {
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<&str> = keys.split('-').collect();
    let key = parts.pop().unwrap_or_default().to_uppercase();
    let mods: String = parts
        .iter()
        .map(|m| match (*m, mac) {
            ("cmd" | "secondary", true) => "⌘",
            ("ctrl", true) => "⌃",
            ("alt", true) => "⌥",
            ("shift", true) => "⇧",
            ("cmd", false) => "Super+",
            ("ctrl" | "secondary", false) => "Ctrl+",
            ("alt", false) => "Alt+",
            ("shift", false) => "Shift+",
            _ => "",
        })
        .collect();
    format!("{mods}{key}")
}

/// What the terminal settings search adds after its commands (canvas 6.8,
/// "Typed in the terminal").
pub const TERMINAL_SETTINGS_HINT: (&str, &str) = (
    "SHOW ALL prints every setting into the transcript",
    "SQL*Plus · \\set and \\pset in psql · status in mysql",
);

/// Whether a typed query is a search for the terminal's settings: a word
/// that starts "terminal" ("term" at least) and one that starts "settings"
/// ("set" at least), in either order.
pub fn asks_for_terminal_settings(query: &str) -> bool {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let starts = |whole: &str, min: usize| words.iter().any(|w| w.len() >= min && whole.starts_with(*w));
    starts("terminal", 4) && starts("settings", 3)
}

impl Row {
    pub fn selectable(&self) -> bool {
        matches!(self, Row::Top { .. } | Row::Item { .. } | Row::Prefix(_) | Row::NewConn { .. } | Row::Folder { .. })
    }

    /// The item the row shows, if it shows one.
    pub fn item(&self) -> Option<usize> {
        match self {
            Row::Top { item, .. } | Row::Item { item, .. } | Row::NewConn { item } => Some(*item),
            _ => None,
        }
    }
}

/// A scored item.
struct Scored {
    item: usize,
    score: i32,
    hits: Vec<usize>,
}

fn score_all(items: &[Item], query: &str, memory: &Memory, now: i64, keep: impl Fn(&Item) -> bool) -> Vec<Scored> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| keep(item))
        .filter_map(|(ix, item)| {
            let m = item.matches(query)?;
            Some(Scored { item: ix, score: m.score + memory.boost(&item.key, now), hits: m.hits })
        })
        .collect()
}

/// Sorts by score, best first; the tab you are on last; ties keep the
/// index order.
fn by_score(items: &[Item], scored: &mut [Scored]) {
    scored.sort_by(|a, b| {
        items[a.item].current.cmp(&items[b.item].current).then(b.score.cmp(&a.score)).then(a.item.cmp(&b.item))
    });
}

/// The order when nothing is typed: the previous tab first, then what was
/// picked in the palette most recently, then the source's own order; the
/// tab you are on last.
fn by_recency(items: &[Item], ixs: &mut [usize]) {
    ixs.sort_by(|&a, &b| {
        let (a, b) = (&items[a], &items[b]);
        a.current
            .cmp(&b.current)
            .then(b.previous.cmp(&a.previous))
            .then(b.used.cmp(&a.used))
            .then(a.rank.cmp(&b.rank))
    });
}

/// The connection every item shares, if they all have the same one.
fn shared_conn(items: &[Item], ixs: impl IntoIterator<Item = usize>) -> Option<SharedString> {
    let mut shared: Option<(Uuid, SharedString)> = None;
    for ix in ixs {
        let item = &items[ix];
        let id = item.connection?;
        match &shared {
            None => shared = Some((id, item.conn_name.clone())),
            Some((s, _)) if *s != id => return None,
            _ => {}
        }
    }
    shared.map(|(_, name)| name).filter(|n| !n.is_empty())
}

/// Appends one group: its header and its rows (`hits` per item).
fn push_group(
    out: &mut Vec<Row>,
    items: &[Item],
    label: impl Into<SharedString>,
    rows: Vec<(usize, Vec<usize>)>,
    show_all: Option<(usize, Scope)>,
) {
    if rows.is_empty() {
        return;
    }
    let conn = shared_conn(items, rows.iter().map(|(ix, _)| *ix));
    let with_conn = conn.is_none();
    out.push(Row::Header { label: label.into(), conn, show_all });
    out.extend(rows.into_iter().map(|(item, hits)| Row::Item { item, hits, with_conn }));
}

/// Groups `ixs` by `key`, keeping the order groups first appear in.
fn group_by<K: PartialEq + Clone>(ixs: &[usize], key: impl Fn(usize) -> K) -> Vec<(K, Vec<usize>)> {
    let mut groups: Vec<(K, Vec<usize>)> = Vec::new();
    for &ix in ixs {
        let k = key(ix);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, list)) => list.push(ix),
            None => groups.push((k, vec![ix])),
        }
    }
    groups
}

/// The rows for `scope` and `query` (trimmed by the caller). `front` is the
/// connection in front: its tables and files are listed first.
#[cfg(test)]
pub fn rows(items: &[Item], scope: Scope, query: &str, memory: &Memory, now: i64, front: Option<Uuid>) -> Vec<Row> {
    rows_with(items, scope, query, memory, now, front, &Live::default())
}

/// What the Connections scope's rows need besides the items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// A scan is running: the Connections header counts "so far".
    pub scanning: bool,
    /// The user's groups in the order they were made, and whether each is
    /// folded (`ProfileStore::groups`, `is_folded`).
    pub folders: Vec<(String, bool)>,
    /// The selected item's key and its place in its group: it stays there
    /// while the others re-sort (rows arriving live).
    pub pin: Option<(String, usize)>,
}

/// [`rows`], with what the Connections scope's rows need of the scan.
pub fn rows_with(
    items: &[Item],
    scope: Scope,
    query: &str,
    memory: &Memory,
    now: i64,
    front: Option<Uuid>,
    live: &Live,
) -> Vec<Row> {
    let query = query.trim();
    let mut rows = match scope {
        Scope::Help => help_rows(),
        Scope::Connections => connection_rows(items, query, live),
        Scope::All if query.is_empty() => recent_rows(items),
        Scope::All => typed_rows(items, query, memory, now),
        scope => scope_rows(items, scope, query, memory, now, front),
    };
    // "terminal set": after the commands, what prints the settings when
    // typed in the terminal itself.
    if matches!(scope, Scope::All | Scope::Actions) && asks_for_terminal_settings(query) {
        let (text, meta) = TERMINAL_SETTINGS_HINT;
        rows.push(Row::Header { label: "Typed in the terminal".into(), conn: None, show_all: None });
        rows.push(Row::Hint { text: text.into(), meta: meta.into() });
    }
    // Nothing typed and nothing there yet: say what will be, and offer the
    // way to start. (A typed query that matches nothing has its own line.)
    if query.is_empty() && !rows.iter().any(Row::selectable) {
        return empty_rows(items, scope, front).unwrap_or(rows);
    }
    rows
}

/// A source's empty state: its note, then the actions it offers (the first
/// preselected), as drawn.
fn empty_rows(items: &[Item], scope: Scope, front: Option<Uuid>) -> Option<Vec<Row>> {
    let front_name = || {
        items.iter().find(|i| matches!(i.target, Target::Connection(id) if Some(id) == front)).map(|i| i.label.to_string())
    };
    let (title, help, offered): (String, &str, &[&str]) = match scope {
        Scope::All => (
            "Nothing recent yet".into(),
            "Tabs, tables, queries and files you open will show up here.",
            &["action:new-connection", "action:add-folder"],
        ),
        Scope::Queries => {
            ("No queries yet".into(), "Every query you run, on any connection, is kept here.", &["action:new-tab"])
        }
        Scope::Tables => (
            match front_name() {
                Some(name) => format!("{name} has no tables, views or functions"),
                None => "No tables, views or functions".into(),
            },
            "Create one in a query tab, then refresh the sidebar to see it here.",
            &["action:new-tab", "pane:refresh-sidebar"],
        ),
        Scope::Files => (
            "No .sql files yet".into(),
            "Scripts you save, and .sql files in folders you add, show up here.",
            &["action:add-folder", "action:new-tab"],
        ),
        Scope::Actions | Scope::Tabs | Scope::Connections | Scope::Help => return None,
    };
    let mut out = vec![Row::Note { title: title.into(), help: help.into() }];
    out.extend(
        offered
            .iter()
            .filter_map(|key| items.iter().position(|i| i.key == *key))
            .map(|item| Row::Item { item, hits: Vec::new(), with_conn: false }),
    );
    Some(out)
}

/// Whether `rows` are a source's empty state.
pub fn is_empty_state(rows: &[Row]) -> bool {
    matches!(rows.first(), Some(Row::Note { .. }))
}

fn help_rows() -> Vec<Row> {
    let mut out = vec![Row::Header { label: "Type a prefix to search one kind".into(), conn: None, show_all: None }];
    out.extend(Scope::TABS.into_iter().skip(1).map(Row::Prefix));
    out
}

/// Nothing typed: Recent tabs, Tables, Recent queries and Files, three each.
fn recent_rows(items: &[Item]) -> Vec<Row> {
    let mut out = Vec::new();
    let count = |scope: Scope| items.iter().filter(|i| i.kind.scope() == scope).count();
    let plain = |ixs: Vec<usize>| -> Vec<(usize, Vec<usize>)> { ixs.into_iter().map(|ix| (ix, Vec::new())).collect() };

    // Tabs you can switch to: never the one you are on.
    let mut tabs: Vec<usize> = (0..items.len())
        .filter(|&ix| matches!(items[ix].kind, Kind::QueryTab | Kind::ConnTab) && !items[ix].current)
        .collect();
    by_recency(items, &mut tabs);
    tabs.truncate(RECENT_CAP);
    let total = count(Scope::Tabs);
    push_group(&mut out, items, "Recent tabs", plain(tabs), Some((total, Scope::Tabs)));

    // Connections (phase 11d): open ones you can switch to, then the
    // others, each in its own order; never the one you are on.
    let mut conns: Vec<usize> = Vec::new();
    for open in [true, false] {
        let mut list: Vec<(usize, &ConnInfo, &str, bool, Option<i64>)> = items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| {
                let info =
                    item.conn.as_ref().filter(|c| item.kind == Kind::Conn && (c.group == ConnGroup::Open) == open && !item.current)?;
                Some((ix, info, item.label.as_ref(), item.current, item.used))
            })
            .collect();
        conns::order_group(if open { ConnGroup::Open } else { ConnGroup::Saved }, &mut list);
        conns.extend(list.into_iter().map(|r| r.0));
    }
    conns.truncate(RECENT_CAP);
    let total = count(Scope::Connections);
    push_group(&mut out, items, "Connections", plain(conns), Some((total, Scope::Connections)));

    // Tables picked before, then those open in a tab, then favorites.
    let mut tables: Vec<usize> = (0..items.len())
        .filter(|&ix| items[ix].kind == Kind::Table && (items[ix].used.is_some() || items[ix].open || items[ix].favorite))
        .collect();
    tables.sort_by(|&a, &b| {
        let (a, b) = (&items[a], &items[b]);
        b.used.cmp(&a.used).then(b.open.cmp(&a.open)).then(b.favorite.cmp(&a.favorite)).then(a.rank.cmp(&b.rank))
    });
    tables.truncate(RECENT_CAP);
    push_group(&mut out, items, "Tables", plain(tables), Some((count(Scope::Tables), Scope::Tables)));

    let mut queries: Vec<usize> = (0..items.len()).filter(|&ix| items[ix].kind == Kind::Query).collect();
    queries.sort_by_key(|&ix| items[ix].rank);
    queries.truncate(RECENT_CAP);
    push_group(&mut out, items, "Recent queries", plain(queries), Some((count(Scope::Queries), Scope::Queries)));

    let mut files: Vec<usize> =
        (0..items.len()).filter(|&ix| matches!(items[ix].kind, Kind::File | Kind::Scratch)).collect();
    by_recency(items, &mut files);
    files.truncate(RECENT_CAP);
    push_group(&mut out, items, "Files", plain(files), Some((count(Scope::Files), Scope::Files)));
    out
}

/// Something typed in All: the Top hit, then each kind's best matches.
fn typed_rows(items: &[Item], query: &str, memory: &Memory, now: i64) -> Vec<Row> {
    // A connection tab is listed once, as its connection.
    let mut scored = score_all(items, query, memory, now, |i| i.kind != Kind::ConnTab);
    if scored.is_empty() {
        return Vec::new();
    }
    by_score(items, &mut scored);
    // The best match that isn't the tab you are on.
    let top_pos = scored.iter().position(|s| !items[s.item].current).unwrap_or(0);
    let top = scored.remove(top_pos);
    let mut out = vec![Row::Header { label: "Top hit".into(), conn: None, show_all: None }, Row::Top { item: top.item, hits: top.hits }];
    let groups: [(&str, &[Kind]); 6] = [
        ("Tables", &[Kind::Table]),
        ("Tabs", &[Kind::QueryTab]),
        ("Connections", &[Kind::Conn]),
        ("Recent queries", &[Kind::Query]),
        ("Files", &[Kind::Scratch, Kind::File]),
        ("Actions", &[Kind::Action]),
    ];
    for (label, kinds) in groups {
        let rows: Vec<(usize, Vec<usize>)> = scored
            .iter()
            .filter(|s| kinds.contains(&items[s.item].kind))
            .take(TYPED_CAP)
            .map(|s| (s.item, s.hits.clone()))
            .collect();
        push_group(&mut out, items, label, rows, None);
    }
    out
}

/// One scope: its kind only, grouped as the scope draws it.
fn scope_rows(items: &[Item], scope: Scope, query: &str, memory: &Memory, now: i64, front: Option<Uuid>) -> Vec<Row> {
    let in_scope = |item: &Item| item.kind.scope() == scope;
    // The scope's items in order: by score when typed, else by recency.
    let (ordered, hits): (Vec<usize>, Vec<Vec<usize>>) = if query.is_empty() {
        let mut ixs: Vec<usize> = (0..items.len()).filter(|&ix| in_scope(&items[ix])).collect();
        if scope == Scope::Queries {
            ixs.sort_by_key(|&ix| items[ix].rank);
        } else {
            by_recency(items, &mut ixs);
        }
        let hits = vec![Vec::new(); ixs.len()];
        (ixs, hits)
    } else {
        let mut scored = score_all(items, query, memory, now, in_scope);
        if scope == Scope::Queries {
            // Recent queries keep their time order.
            scored.sort_by_key(|s| items[s.item].rank);
        } else {
            by_score(items, &mut scored);
        }
        scored.into_iter().map(|s| (s.item, s.hits)).unzip()
    };
    let total = ordered.len();
    let shown = total.min(SCOPE_CAP);
    let hits_of = |ix: usize| -> Vec<usize> {
        ordered.iter().position(|o| *o == ix).map(|p| hits[p].clone()).unwrap_or_default()
    };
    let ordered: Vec<usize> = ordered[..shown].to_vec();
    let with_hits = |ixs: Vec<usize>| -> Vec<(usize, Vec<usize>)> { ixs.into_iter().map(|ix| (ix, hits_of(ix))).collect() };

    let mut out = Vec::new();
    match scope {
        Scope::Actions => {
            let (recent, rest): (Vec<usize>, Vec<usize>) = if query.is_empty() {
                let mut recent: Vec<usize> = ordered.iter().copied().filter(|&ix| items[ix].used.is_some()).collect();
                recent.sort_by(|&a, &b| items[b].used.cmp(&items[a].used));
                recent.truncate(TYPED_CAP);
                let mut rest: Vec<usize> = ordered.iter().copied().filter(|ix| !recent.contains(ix)).collect();
                rest.sort_by_key(|&ix| items[ix].rank);
                (recent, rest)
            } else {
                (Vec::new(), ordered.clone())
            };
            push_group(&mut out, items, "Recently used", with_hits(recent), None);
            let is_pane = |ix: &usize| matches!(items[*ix].icon_group(), IconGroup::Pane);
            let (panes, actions): (Vec<usize>, Vec<usize>) = rest.into_iter().partition(is_pane);
            push_group(&mut out, items, "Actions", with_hits(actions), None);
            push_group(&mut out, items, "Panes", with_hits(panes), None);
        }
        Scope::Tabs => {
            let query_tabs: Vec<usize> = ordered.iter().copied().filter(|&ix| items[ix].kind == Kind::QueryTab).collect();
            for (_, group) in group_by(&query_tabs, |ix| items[ix].connection) {
                push_group(&mut out, items, "Query tabs", with_hits(group), None);
            }
            let conns: Vec<usize> = ordered.iter().copied().filter(|&ix| items[ix].kind == Kind::ConnTab).collect();
            push_group(&mut out, items, "Connection tabs", with_hits(conns), None);
        }
        Scope::Files => {
            // Each connection's scratch file first, then the .sql files.
            let (scratch, files): (Vec<usize>, Vec<usize>) =
                ordered.iter().copied().partition(|&ix| items[ix].kind == Kind::Scratch);
            push_group(&mut out, items, "Scratch files", with_hits(scratch), None);
            let mut groups = group_by(&files, |ix| items[ix].connection);
            groups.sort_by_key(|(conn, _)| front.is_none() || *conn != front);
            for (_, group) in groups {
                push_group(&mut out, items, "Files", with_hits(group), None);
            }
        }
        Scope::Tables => {
            let label = "Tables";
            let mut groups = group_by(&ordered, |ix| items[ix].connection);
            // The connection you are on first; the others keep their order.
            groups.sort_by_key(|(conn, _)| front.is_none() || *conn != front);
            for (_, group) in groups {
                push_group(&mut out, items, label, with_hits(group), None);
            }
        }
        Scope::Queries => {
            // One list, newest first; each row's time says the day (board
            // 7.10). The header names the shortcut that opens it.
            push_group(&mut out, items, recent_queries_label(), with_hits(ordered.clone()), None);
        }
        Scope::All | Scope::Connections | Scope::Help => {}
    }
    if total > shown {
        out.push(Row::More { shown, total });
    }
    out
}

/// The Connections scope (board `ConnGroups`): Open, then every other
/// connection by the user's groups (in the order they were made, folded
/// ones closed unless typing), then those in no group, each list in its
/// order (`conns::order_group`) with the selected one kept where it was;
/// then "+ New connection…". No Saved or Found: imported connections are
/// just connections.
fn connection_rows(items: &[Item], query: &str, live: &Live) -> Vec<Row> {
    type Entry<'a> = (usize, &'a ConnInfo, &'a str, bool, Option<i64>);
    let mut out = Vec::new();
    let mut hits: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    let mut open: Vec<Entry> = Vec::new();
    let mut others: Vec<Entry> = Vec::new();
    let mut total = 0;
    for (ix, item) in items.iter().enumerate() {
        let Some(info) = item.conn.as_ref().filter(|_| item.kind == Kind::Conn) else { continue };
        total += 1;
        if !query.is_empty() {
            let Some(m) = item.matches(query) else { continue };
            hits.insert(ix, m.hits);
        }
        let entry = (ix, info, item.label.as_ref(), item.current, item.used);
        if info.group == ConnGroup::Open { open.push(entry) } else { others.push(entry) }
    }
    // One list in its order, the selected one kept in place.
    let ordered = |group: ConnGroup, mut list: Vec<Entry>| -> Vec<usize> {
        conns::order_group(group, &mut list);
        let mut order: Vec<usize> = list.iter().map(|r| r.0).collect();
        if let Some((key, at)) = &live.pin
            && let Some(selected) = order.iter().copied().find(|&ix| items[ix].key == *key)
        {
            conns::pin_in_place(&mut order, &selected, *at);
        }
        order
    };
    let mut push_items = |out: &mut Vec<Row>, order: Vec<usize>| {
        out.extend(order.into_iter().map(|ix| Row::Item { item: ix, hits: hits.remove(&ix).unwrap_or_default(), with_conn: false }));
    };
    if !open.is_empty() {
        out.push(Row::Group { label: "Open".into(), meta: open.len().to_string().into() });
        let order = ordered(ConnGroup::Open, open);
        push_items(&mut out, order);
    }
    if !others.is_empty() || (query.is_empty() && !live.folders.is_empty()) {
        // The groups as made, then any a connection names that the list lacks.
        let mut folders: Vec<(String, bool)> = live.folders.clone();
        for (_, info, ..) in &others {
            if let Some(f) = &info.folder
                && !folders.iter().any(|(p, _)| p == f)
            {
                folders.push((f.clone(), false));
            }
        }
        let typing = !query.is_empty();
        let mut body = Vec::new();
        let mut groups = 0;
        for (path, folded) in folders {
            let members: Vec<Entry> = others.iter().copied().filter(|e| e.1.folder.as_deref() == Some(path.as_str())).collect();
            // Every group has its header (its open ones are under Open); while
            // typing, only those with a match.
            if typing && members.is_empty() {
                continue;
            }
            groups += 1;
            let folded = folded && !typing;
            body.push(Row::Folder { path: path.clone().into(), count: members.len(), folded });
            if !folded {
                let order = ordered(ConnGroup::Saved, members);
                push_items(&mut body, order);
            }
        }
        let loose: Vec<Entry> = others.iter().copied().filter(|e| e.1.folder.is_none()).collect();
        let order = ordered(ConnGroup::Saved, loose);
        push_items(&mut body, order);
        let count = if typing { others.len() } else { total };
        out.push(Row::Group { label: "Connections".into(), meta: conns::connections_meta(count, groups, live.scanning).into() });
        out.extend(body);
    }
    if let Some(item) = items.iter().position(|i| i.key == NEW_CONNECTION) {
        out.push(Row::NewConn { item });
    }
    out
}

/// The New connection action's key.
pub const NEW_CONNECTION: &str = "action:new-connection";

/// The row selected when the rows are new: the first that isn't the tab
/// you are on ("This tab" is listed, never selected first).
pub fn first_pick(items: &[Item], rows: &[Row], selectable: &[usize]) -> usize {
    selectable
        .iter()
        .position(|&r| !matches!(rows[r], Row::Folder { .. }) && rows[r].item().is_none_or(|i| !items[i].current))
        .unwrap_or(0)
}

/// The place of row `row` in its connections list (0 the first after the
/// section's or group's header), to keep it there across a re-sort.
///
/// Connections in no group follow the last group's rows without a header
/// of their own: their place counts only them.
pub fn place_in_group(items: &[Item], rows: &[Row], row: usize) -> Option<usize> {
    let row = row.min(rows.len().checked_sub(1)?);
    let header = rows[..=row].iter().rposition(|r| matches!(r, Row::Group { .. } | Row::Folder { .. }))?;
    let loose = |r: &Row| {
        r.item()
            .and_then(|i| items.get(i)?.conn.as_ref())
            .is_some_and(|c| c.group != ConnGroup::Open && c.folder.is_none())
    };
    if loose(&rows[row]) {
        Some(rows[header + 1..row].iter().filter(|r| loose(r)).count())
    } else {
        Some(row - header - 1)
    }
}

/// Which actions group an item belongs to.
enum IconGroup {
    Pane,
    Action,
}

impl Item {
    fn icon_group(&self) -> IconGroup {
        if self.key.starts_with("pane:") { IconGroup::Pane } else { IconGroup::Action }
    }
}

/// The selectable rows' positions in `rows`.
pub fn selectable(rows: &[Row]) -> Vec<usize> {
    rows.iter().enumerate().filter(|(_, r)| r.selectable()).map(|(ix, _)| ix).collect()
}

/// The prefix the box starts with, when it names a scope: `("#", "ord")`
/// for `#ord`. Only in All; `?` alone opens the listing and stays in the box.
pub fn split_prefix(text: &str) -> Option<(Scope, &str)> {
    let mut chars = text.chars();
    let first = chars.next()?;
    let scope = Scope::from_prefix(first)?;
    Some((scope, chars.as_str()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn item(kind: Kind, label: &str) -> Item {
        Item {
            kind,
            key: format!("{kind:?}:{label}"),
            label: label.to_string().into(),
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
            open: false,
            current: false,
            previous: false,
            favorite: false,
            used: None,
            conn: None,
            rank: 0,
            target: Target::Command(0),
        }
    }

    fn on(mut item: Item, conn: Uuid, name: &str) -> Item {
        item.connection = Some(conn);
        item.conn_name = name.to_string().into();
        item
    }

    fn table(name: &str, conn: Uuid, conn_name: &str) -> Item {
        let mut t = on(item(Kind::Table, name), conn, conn_name);
        t.qualified = Some(format!("public.{name}").into());
        t.detail = "public".into();
        t
    }

    fn labels(items: &[Item], rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Header { label, conn, show_all } => {
                    let mut s = format!("# {label}");
                    if let Some(c) = conn {
                        s.push_str(&format!(" · {c}"));
                    }
                    if let Some((n, scope)) = show_all {
                        s.push_str(&format!(" [{n} {}]", scope.prefix().unwrap_or(' ')));
                    }
                    s
                }
                Row::Top { item, .. } => format!("TOP {}", items[*item].label),
                Row::Item { item, .. } => items[*item].label.to_string(),
                Row::Prefix(s) => format!("{}", s.prefix().unwrap()),
                Row::Group { label, meta } => format!("## {label} [{meta}]"),
                Row::Folder { path, count, folded } => format!("{} {} {count}", if *folded { ">" } else { "v" }, conns::folder_label(path)),
                Row::NewConn { item } => format!("NEW {}", items[*item].label),
                Row::More { shown, total } => format!("more {shown}/{total}"),
                Row::Note { title, .. } => format!("NOTE {title}"),
                Row::Hint { text, .. } => format!("HINT {text}"),
            })
            .collect()
    }

    #[test]
    fn terminal_set_finds_the_terminal_settings_commands_then_what_to_type() {
        let action = |label: &str, key: &str, keywords: &str| {
            let mut a = item(Kind::Action, label);
            a.key = format!("action:{key}");
            a.keywords = keywords.to_string().into();
            a
        };
        let mut items = vec![
            action("Terminal settings", "terminal-settings", ""),
            action("Reset terminal settings to defaults…", "reset-terminal-settings", "defaults"),
            action("Preferences › Terminal", "terminal-preferences", "settings defaults"),
            action("New terminal", "new-terminal", "settings"),
            action("Run statement", "run-statement", ""),
        ];
        for (rank, it) in items.iter_mut().enumerate() {
            it.rank = rank as u32;
        }
        let typed = rows(&items, Scope::All, "terminal set", &Memory::default(), 0, None);
        let shown = labels(&items, &typed);
        for label in ["Terminal settings", "Reset terminal settings to defaults…", "Preferences › Terminal", "New terminal"] {
            assert!(shown.iter().any(|l| l.ends_with(label)), "“terminal set” finds {label:?}: {shown:?}");
        }
        assert!(!shown.iter().any(|l| l.ends_with("Run statement")));
        assert_eq!(
            &shown[shown.len() - 2..],
            ["# Typed in the terminal", "HINT SHOW ALL prints every setting into the transcript"],
            "the note comes last"
        );
        assert!(!typed.last().unwrap().selectable(), "the note only tells");
        // The same in the Actions scope; not for a plain "terminal".
        let scoped = labels(&items, &rows(&items, Scope::Actions, "terminal set", &Memory::default(), 0, None));
        assert_eq!(scoped.last().map(String::as_str), Some("HINT SHOW ALL prints every setting into the transcript"));
        let plain = labels(&items, &rows(&items, Scope::All, "terminal", &Memory::default(), 0, None));
        assert!(!plain.iter().any(|l| l.starts_with("HINT")));
        assert!(asks_for_terminal_settings("term sett") && asks_for_terminal_settings("settings Terminal"));
        assert!(!asks_for_terminal_settings("set") && !asks_for_terminal_settings("terminal"));
    }

    #[test]
    fn scopes_cycle_and_prefixes_map_both_ways() {
        assert_eq!(Scope::All.step(true), Scope::Actions);
        assert_eq!(Scope::All.step(false), Scope::Queries);
        assert_eq!(Scope::Queries.step(true), Scope::All);
        for scope in Scope::TABS.into_iter().skip(1).chain([Scope::Help]) {
            assert_eq!(Scope::from_prefix(scope.prefix().unwrap()), Some(scope));
        }
        assert_eq!(split_prefix("#ord"), Some((Scope::Tables, "ord")));
        assert_eq!(split_prefix("!"), Some((Scope::Queries, "")));
        assert_eq!(split_prefix("ord"), None);
        assert!(!Scope::Actions.has_preview() && !Scope::Help.has_preview() && Scope::Tables.has_preview());
    }

    #[test]
    fn typed_query_puts_the_top_hit_first_then_groups_in_order() {
        let (p, s) = (Uuid::new_v4(), Uuid::new_v4());
        let mut prod_orders = table("orders", p, "nfs-prod");
        prod_orders.open = true;
        prod_orders.key = "table:prod:public.orders".into();
        let items = vec![
            item(Kind::Action, "Toggle word wrap"),
            table("orders", s, "shop"),
            table("order_items", s, "shop"),
            prod_orders,
            on(item(Kind::QueryTab, "orders report"), s, "shop"),
            item(Kind::Action, "Run statement"),
        ];
        let mut memory = Memory::default();
        memory.record(&items[3].key, 1_000);
        let rows = rows(&items, Scope::All, " ord ", &memory, 1_000, None);
        assert_eq!(
            labels(&items, &rows),
            vec!["# Top hit", "TOP orders", "# Tables · shop", "orders", "order_items", "# Tabs · shop", "orders report", "# Actions", "Toggle word wrap"]
        );
        assert!(matches!(rows[1], Row::Top { item: 3, .. }), "the table used before wins the tie");
        // The Tables group shares shop, so its rows don't repeat it.
        assert!(matches!(rows[3], Row::Item { with_conn: false, .. }));
        assert!(matches!(&rows[8], Row::Item { hits, .. } if hits == &vec![8, 9, 10]));
    }

    #[test]
    fn the_empty_box_shows_recent_groups_capped_with_show_all() {
        let (p, s) = (Uuid::new_v4(), Uuid::new_v4());
        let mut items = Vec::new();
        let mut current = on(item(Kind::QueryTab, "orders"), p, "nfs-prod");
        current.current = true;
        items.push(current);
        let mut later = on(item(Kind::QueryTab, "Query 3"), p, "nfs-prod");
        later.rank = 2;
        items.push(later);
        let mut previous = on(item(Kind::QueryTab, "chargebacks_daily.sql"), p, "nfs-prod");
        previous.previous = true;
        previous.rank = 5;
        items.push(previous);
        let mut conn = item(Kind::ConnTab, "shop");
        conn.rank = 9;
        items.push(conn);
        items.push(item(Kind::ConnTab, "more"));
        for i in 0..5 {
            let mut q = on(item(Kind::Query, &format!("SELECT {i}")), s, "shop");
            q.rank = i;
            items.push(q);
        }
        let mut t = table("customers", s, "shop");
        t.used = Some(10);
        items.push(t);
        items.push(table("never_used", s, "shop"));
        let rows = rows(&items, Scope::All, "", &Memory::default(), 0, None);
        assert_eq!(
            labels(&items, &rows),
            vec![
                "# Recent tabs [5 @]",
                "chargebacks_daily.sql",
                "more",
                "Query 3",
                "# Tables · shop [2 #]",
                "customers",
                "# Recent queries · shop [5 !]",
                "SELECT 0",
                "SELECT 1",
                "SELECT 2",
            ]
        );
        assert_eq!(selectable(&rows)[0], 1, "the previous tab is preselected");
    }

    #[test]
    fn tabs_scope_groups_by_connection_and_lists_the_current_tab_last() {
        let (p, s) = (Uuid::new_v4(), Uuid::new_v4());
        let mut now = on(item(Kind::QueryTab, "orders"), p, "nfs-prod");
        now.current = true;
        let mut prev = on(item(Kind::QueryTab, "chargebacks_daily.sql"), p, "nfs-prod");
        prev.previous = true;
        let mut here = item(Kind::ConnTab, "nfs-prod");
        here.current = true;
        let items = vec![
            now,
            prev,
            on(item(Kind::QueryTab, "Query 3"), p, "nfs-prod"),
            on(item(Kind::QueryTab, "orders report"), s, "shop"),
            here,
            item(Kind::ConnTab, "shop"),
            item(Kind::Conn, "nfs-uat"),
        ];
        let rows = rows(&items, Scope::Tabs, "", &Memory::default(), 0, None);
        assert_eq!(
            labels(&items, &rows),
            vec![
                "# Query tabs · nfs-prod",
                "chargebacks_daily.sql",
                "Query 3",
                "orders",
                "# Query tabs · shop",
                "orders report",
                "# Connection tabs",
                "shop",
                "nfs-prod",
            ],
            "saved connections are in the + scope now"
        );
    }

    #[test]
    fn actions_scope_lists_recently_used_first_and_panes_apart() {
        let mut items = vec![item(Kind::Action, "Run statement"), item(Kind::Action, "Format SQL"), item(Kind::Action, "Explain")];
        let mut pane = item(Kind::Action, "Toggle sidebar");
        pane.key = "pane:toggle-sidebar".into();
        items.push(pane);
        for (rank, it) in items.iter_mut().enumerate() {
            it.rank = rank as u32;
        }
        items[1].used = Some(5);
        let rows = rows(&items, Scope::Actions, "", &Memory::default(), 0, None);
        assert_eq!(
            labels(&items, &rows),
            vec!["# Recently used", "Format SQL", "# Actions", "Run statement", "Explain", "# Panes", "Toggle sidebar"]
        );
        let typed = super::rows(&items, Scope::Actions, "tog", &Memory::default(), 0, None);
        assert_eq!(labels(&items, &typed), vec!["# Panes", "Toggle sidebar"]);
    }

    #[test]
    fn recent_queries_are_one_list_in_time_order_under_their_shortcut() {
        let s = Uuid::new_v4();
        let mut items = Vec::new();
        for (i, sql) in ["SELECT * FROM dispute_txn", "SELECT 1", "UPDATE dispute_txn SET x = 1", "SELECT dispute"].iter().enumerate() {
            let mut q = on(item(Kind::Query, sql), s, "shop");
            q.rank = i as u32;
            items.push(q);
        }
        let rows = rows(&items, Scope::Queries, "disp", &Memory::default(), 0, None);
        let header = format!("# {} · shop", recent_queries_label());
        assert_eq!(
            labels(&items, &rows),
            vec![header.as_str(), "SELECT * FROM dispute_txn", "UPDATE dispute_txn SET x = 1", "SELECT dispute"]
        );
    }

    #[test]
    fn the_recent_queries_header_names_its_keys_as_drawn() {
        if cfg!(target_os = "macos") {
            assert_eq!(recent_queries_label(), "Recent queries · ⌘Y", "board 7.10");
        } else {
            assert_eq!(recent_queries_label(), "Recent queries · Ctrl+H");
        }
    }

    #[test]
    fn a_dot_matches_the_schema_and_a_long_scope_is_capped() {
        let s = Uuid::new_v4();
        let t = table("orders", s, "shop");
        assert_eq!(t.matches("public.ord").map(|m| m.hits), Some(vec![0, 1, 2]));
        assert!(t.matches("audit.ord").is_none());
        let items: Vec<Item> = (0..SCOPE_CAP + 5).map(|i| table(&format!("t{i}"), s, "shop")).collect();
        let rows = rows(&items, Scope::Tables, "", &Memory::default(), 0, None);
        assert_eq!(rows.last(), Some(&Row::More { shown: SCOPE_CAP, total: SCOPE_CAP + 5 }));
        assert_eq!(rows.iter().filter(|r| r.item().is_some()).count(), SCOPE_CAP);
    }

    #[test]
    fn later_words_may_name_the_schema_or_connection() {
        let (pg, my) = (Uuid::new_v4(), Uuid::new_v4());
        let mut t = table("jnana_sessions", my, "crm");
        t.detail = "shop".into();
        assert_eq!(t.matches("jnana_sessions shop").map(|m| m.hits.len()), Some(14), "hits stay on the name");
        assert!(t.matches("jnana_sess crm").is_some());
        assert!(t.matches("jnana_sess audit").is_none());
        assert!(table("jnana_sessions", pg, "orders").matches("jnana_sessions shop").is_none(), "its schema is public");
        let tog = item(Kind::Action, "Toggle word wrap");
        assert!(tog.matches("toggle word").is_some(), "a name with spaces still matches whole");
    }

    #[test]
    fn the_front_connection_is_listed_first() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let items = vec![table("orders", a, "orders"), table("customers", b, "crm")];
        let first_header = |front| {
            rows(&items, Scope::Tables, "", &Memory::default(), 0, front)
                .into_iter()
                .find_map(|r| match r {
                    Row::Header { conn, .. } => conn,
                    _ => None,
                })
        };
        assert_eq!(first_header(Some(b)).as_deref(), Some("crm"));
        assert_eq!(first_header(Some(a)).as_deref(), Some("orders"));
    }

    #[test]
    fn an_empty_source_says_what_it_will_hold_and_offers_a_start() {
        let mut new_conn = item(Kind::Action, "New connection…");
        new_conn.key = "action:new-connection".into();
        let mut folder = item(Kind::Action, "Add folder…");
        folder.key = "action:add-folder".into();
        let mut new_tab = item(Kind::Action, "New query tab");
        new_tab.key = "action:new-tab".into();
        let mut refresh = item(Kind::Action, "Refresh sidebar");
        refresh.key = "pane:refresh-sidebar".into();
        let s = Uuid::new_v4();
        let mut conn = item(Kind::ConnTab, "nfs-dev");
        conn.target = Target::Connection(s);
        let items = vec![new_conn, folder, new_tab, refresh];
        let memory = Memory::default();
        let names = |rows: &[Row], items: &[Item]| -> Vec<String> {
            rows.iter()
                .map(|r| match r {
                    Row::Note { title, .. } => format!("NOTE {title}"),
                    r => items[r.item().unwrap()].label.to_string(),
                })
                .collect()
        };
        let recent = rows(&items, Scope::All, "", &memory, 0, None);
        assert!(is_empty_state(&recent));
        assert_eq!(names(&recent, &items), vec!["NOTE Nothing recent yet", "New connection…", "Add folder…"]);
        assert_eq!(selectable(&recent), vec![1, 2], "the first action is preselected");
        let queries = rows(&items, Scope::Queries, "", &memory, 0, None);
        assert_eq!(names(&queries, &items), vec!["NOTE No queries yet", "New query tab"]);
        let mut with_conn = items.clone();
        with_conn.push(conn);
        let tables = rows(&with_conn, Scope::Tables, "", &memory, 0, Some(s));
        assert_eq!(names(&tables, &with_conn), vec!["NOTE nfs-dev has no tables, views or functions", "New query tab", "Refresh sidebar"]);
        let files = rows(&items, Scope::Files, "", &memory, 0, None);
        assert_eq!(names(&files, &items), vec!["NOTE No .sql files yet", "Add folder…", "New query tab"]);
        // Typed text that matches nothing keeps its own line.
        assert!(rows(&items, Scope::Files, "zzz", &memory, 0, None).is_empty());
    }

    #[test]
    fn rows_name_their_connection_unless_the_header_does() {
        let s = Uuid::new_v4();
        let mut q = on(item(Kind::Query, "SELECT 1"), s, "shop");
        q.sub = "1 row · 2 ms".into();
        assert_eq!(q.sub_text(true), "shop · 1 row · 2 ms");
        assert_eq!(q.sub_text(false), "1 row · 2 ms");
        assert_eq!(q.detail_text(true), "", "a two-line row names its connection once, on its second line");
        q.file_note = "reports/monthly.sql".into();
        assert_eq!(q.sub_text(true), "reports/monthly.sql · shop · 1 row · 2 ms", "as drawn: the file first");
        assert_eq!(q.sub_text(false), "reports/monthly.sql · 1 row · 2 ms");
        let t = table("orders", s, "shop");
        assert_eq!(t.detail_text(true), "public · shop");
        assert_eq!(t.detail_text(false), "public");
        let tab = on(item(Kind::QueryTab, "Query 1"), s, "shop");
        assert_eq!(tab.detail_text(true), "shop");
        assert_eq!(help_rows().iter().filter(|r| r.selectable()).count(), 6);
    }

    fn conn(label: &str, group: ConnGroup, state: conns::ConnState) -> Item {
        let mut i = item(Kind::Conn, label);
        i.conn = Some(ConnInfo {
            group,
            engine: jnana_db::Engine::Postgres,
            mark: jnana_db::EngineMark::Postgres,
            address: "localhost:5432/shop".into(),
            state,
            fresh: false,
            visit: u32::MAX,
            tried_at: None,
            folder: None,
            last_used: None,
            earlier: false,
            not_answering: false,
        });
        i
    }

    fn in_folder(mut i: Item, folder: &str) -> Item {
        i.conn.as_mut().unwrap().folder = Some(folder.into());
        i
    }

    fn connections_items() -> Vec<Item> {
        use conns::{ConnState as S, Sign};
        let ok = || S::Sign(Sign::Ok { user: "u".into(), server: "PostgreSQL 16".into() });
        let mut this_tab = conn("shop-maria", ConnGroup::Open, S::Connected);
        this_tab.current = true;
        this_tab.conn.as_mut().unwrap().visit = 0;
        let mut previous = conn("shop-pg", ConnGroup::Open, S::Connected);
        previous.previous = true;
        previous.conn.as_mut().unwrap().visit = 1;
        let mut new_conn = item(Kind::Action, "New connection…");
        new_conn.key = NEW_CONNECTION.into();
        vec![
            this_tab,
            in_folder(conn("analytics", ConnGroup::Found, S::Sign(Sign::NoPassword)), "prod/finance"),
            in_folder(conn("shop-prod", ConnGroup::Found, ok()), "Shop"),
            previous,
            conn("ora-free", ConnGroup::Saved, ok()),
            in_folder(conn("BILL", ConnGroup::Found, S::Sign(Sign::Refused { message: String::new(), server: None })), "Billing"),
            conn("reports", ConnGroup::Found, ok()),
            new_conn,
        ]
    }

    fn folders(folded: &[&str]) -> Vec<(String, bool)> {
        ["Shop", "Billing", "prod/finance"].iter().map(|f| (f.to_string(), folded.contains(f))).collect()
    }

    #[test]
    fn connections_are_open_then_by_group_with_no_sources() {
        let items = connections_items();
        let live = Live { scanning: false, folders: folders(&["prod/finance"]), pin: None };
        let rows = rows_with(&items, Scope::Connections, "", &Memory::default(), 0, None, &live);
        assert_eq!(
            labels(&items, &rows),
            vec![
                "## Open [2]",
                "shop-pg",
                "shop-maria",
                "## Connections [7 in 3 groups]",
                "v Shop 1",
                "shop-prod",
                "v Billing 1",
                "BILL",
                "> prod / finance 1",
                "ora-free",
                "reports",
                "NEW New connection…",
            ],
            "board ConnGroups: no Saved or Found"
        );
        let selectable = selectable(&rows);
        assert_eq!(first_pick(&items, &rows, &selectable), 0, "the previous tab first");
        // Typed: folded groups open, New connection stays last.
        let typed = labels(&items, &rows_with(&items, Scope::Connections, "a", &Memory::default(), 0, None, &live));
        assert!(typed.contains(&"analytics".to_string()), "a folded group opens while typing: {typed:?}");
        // A group's name lists its connections.
        let by_group = labels(&items, &rows_with(&items, Scope::Connections, "billing", &Memory::default(), 0, None, &live));
        assert_eq!(by_group, vec!["## Connections [1 in 1 group]", "v Billing 1", "BILL", "NEW New connection…"]);
        let nested = labels(&items, &rows_with(&items, Scope::Connections, "prod / fin", &Memory::default(), 0, None, &live));
        assert!(nested.contains(&"analytics".to_string()), "{nested:?}");
        // While scanning the count is "so far".
        let live = Live { scanning: true, ..live };
        let scanning = labels(&items, &rows_with(&items, Scope::Connections, "", &Memory::default(), 0, None, &live));
        assert!(scanning.contains(&"## Connections [7 so far in 3 groups]".to_string()), "{scanning:?}");
    }

    #[test]
    fn every_group_has_its_header_even_with_its_ones_open() {
        // QA 11e: Shop holds only the open one, Reports is empty; the
        // others are in no group. Still "3 in 2 groups" with both headers.
        let items = connections_items();
        let live = Live { scanning: false, folders: vec![("Shop".into(), false), ("Reports".into(), true)], pin: None };
        let plain: Vec<Item> = items
            .into_iter()
            .map(|mut i| {
                if let Some(c) = i.conn.as_mut() {
                    c.folder = None;
                }
                i
            })
            .collect();
        let shown = labels(&plain, &rows_with(&plain, Scope::Connections, "", &Memory::default(), 0, None, &live));
        assert_eq!(&shown[3..6], &["## Connections [7 in 2 groups]", "v Shop 0", "> Reports 0"], "{shown:?}");
        // Typing hides groups without a match.
        let typed = labels(&plain, &rows_with(&plain, Scope::Connections, "ora", &Memory::default(), 0, None, &live));
        assert!(!typed.iter().any(|l| l.contains("Reports")), "{typed:?}");
    }

    #[test]
    fn this_tab_alone_is_never_selected_first() {
        let items: Vec<Item> = connections_items().into_iter().filter(|i| i.label != "shop-pg").collect();
        // The groups in the order they were made: Shop first.
        let live = Live { scanning: false, folders: folders(&[]), pin: None };
        let rows = rows_with(&items, Scope::Connections, "", &Memory::default(), 0, None, &live);
        let selectable = selectable(&rows);
        let pick = first_pick(&items, &rows, &selectable);
        // Group headers are selectable (Enter folds them), never picked first.
        assert_eq!(rows[selectable[pick]].item().map(|i| items[i].label.to_string()).as_deref(), Some("shop-prod"));
    }

    #[test]
    fn the_selected_connection_keeps_its_place_while_others_re_sort() {
        use conns::{ConnState as S, Sign};
        let mut items = connections_items();
        let rows0 = rows(&items, Scope::Connections, "", &Memory::default(), 0, None);
        // reports is selected, second of those in no group.
        let reports = rows0.iter().position(|r| r.item().is_some_and(|i| items[i].label == "reports")).unwrap();
        let at = place_in_group(&items, &rows0, reports).unwrap();
        // A new one arrives (just found): it sorts first.
        let mut crm = conn("crm", ConnGroup::Found, S::Sign(Sign::Ok { user: "u".into(), server: String::new() }));
        crm.conn.as_mut().unwrap().fresh = true;
        items.push(crm);
        let key = items.iter().find(|i| i.label == "reports").unwrap().key.clone();
        let live = Live { scanning: true, folders: Vec::new(), pin: Some((key, at)) };
        let rows1 = rows_with(&items, Scope::Connections, "", &Memory::default(), 0, None, &live);
        let reports1 = rows1.iter().position(|r| r.item().is_some_and(|i| items[i].label == "reports")).unwrap();
        assert_eq!(place_in_group(&items, &rows1, reports1), Some(at), "the selected row keeps its place");
        assert_eq!(at, 1, "second of those in no group, past the last group's rows");
    }

    #[test]
    fn the_empty_box_lists_connections_after_recent_tabs() {
        let items = connections_items();
        let rows = rows(&items, Scope::All, "", &Memory::default(), 0, None);
        assert_eq!(
            labels(&items, &rows),
            vec!["# Connections [7 +]", "shop-pg", "ora-free", "reports"],
            "the tab you are on is left out; open, then the others"
        );
    }

    #[test]
    fn in_all_connections_are_one_group_and_tabs_only_query_tabs() {
        let mut items = connections_items();
        items.push(item(Kind::ConnTab, "shop-pg"));
        let rows = rows(&items, Scope::All, "shop-p", &Memory::default(), 0, None);
        let shown = labels(&items, &rows);
        assert_eq!(shown.iter().filter(|l| l.ends_with("shop-pg")).count(), 1, "listed once: {shown:?}");
        assert!(shown.contains(&"# Connections".to_string()), "{shown:?}");
        assert_eq!(Scope::from_prefix('+'), Some(Scope::Connections));
        assert_eq!(Scope::Tabs.step(true), Scope::Connections);
        assert_eq!(Scope::Connections.step(true), Scope::Tables);
    }
}
