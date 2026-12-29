//! Recent views of a table (phase 22, boards TT7 and TT8).
//!
//! A view is what the table query bar and the grid's columns say: the
//! filters (All of / Any of), sort and group, and the pinned, hidden and
//! ordered columns. Not part of it: widths, the limit, the paging position,
//! the scroll.
//!
//! The last [`KEPT`] unique views per connection + schema.table are kept,
//! newest first, in `table-views.json` beside `column-pins.json`. A view is
//! saved when the grid finishes loading a new filter, sort or group
//! ([`RecentViews::record`]); pin, hide, unhide and move change the top entry
//! in place ([`RecentViews::update_top`]). Showing a listed view moves it to
//! the top; nothing is listed twice; an eleventh drops the oldest. A failed
//! load keeps nothing (the caller records only loads that finished).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use jnana_db::sql::{Filter, TableQuery};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::table_state::TableState;

/// Views kept per table.
pub const KEPT: usize = 10;

/// The file, in the settings folder.
pub const FILE_NAME: &str = "table-views.json";

/// One view of a table.
#[derive(Debug, Clone)]
pub struct TableView {
    pub filters: Vec<Filter>,
    /// Filters joined with OR (Any of).
    pub any: bool,
    /// Column and descending, in priority order.
    pub sorts: Vec<(String, bool)>,
    /// The column grouped by (one row per value with its count).
    pub group: Option<String>,
    /// Pinned columns, in pin order.
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
    /// The column order when moved; empty is the server's order.
    pub order: Vec<String>,
    /// When it was last shown.
    pub shown_at: DateTime<Local>,
}

impl Default for TableView {
    fn default() -> Self {
        Self {
            filters: Vec::new(),
            any: false,
            sorts: Vec::new(),
            group: None,
            pinned: Vec::new(),
            hidden: Vec::new(),
            order: Vec::new(),
            shown_at: Local::now(),
        }
    }
}

impl TableView {
    /// The view of `query` (its filters and sort) with `group` and the columns.
    pub fn new(query: &TableQuery, group: Option<String>, pinned: Vec<String>, hidden: Vec<String>, order: Vec<String>) -> Self {
        Self { filters: query.filters.clone(), any: query.any, sorts: query.sorts.clone(), group, pinned, hidden, order, shown_at: Local::now() }
    }

    /// Same view: every part matches; filters and hidden columns as sets.
    pub fn same(&self, other: &Self) -> bool {
        self.same_rows(other) && self.pinned == other.pinned && same_set(&self.hidden, &other.hidden) && self.order == other.order
    }

    /// Same rows: filters (as a set, with All of / Any of), sort and group.
    /// Switching to a view whose rows differ runs the table query again;
    /// otherwise only the columns change and nothing runs.
    pub fn same_rows(&self, other: &Self) -> bool {
        same_set(&self.filters, &other.filters)
            && (self.filters.len() < 2 || self.any == other.any)
            && self.sorts == other.sorts
            && self.group == other.group
    }

    /// The key its aggregation values are kept under (decision 12): the rows
    /// it shows, so sort, pins, hidden and moved columns share values.
    pub fn values_key(&self) -> String {
        let mut filters: Vec<String> = self.filters.iter().map(filter_words).collect();
        filters.sort();
        format!("{}|{}", if self.any && self.filters.len() > 1 { "any" } else { "all" }, filters.join("\u{1f}"))
    }

    /// One line in the bar's own words, newest information first:
    /// "qty >= 2 · sort cart_id ↑ · 2 hidden · id, note pinned",
    /// "group qty", "columns moved", or "All rows".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.filters.is_empty() {
            let join = if self.any { " or " } else { " · " };
            parts.push(self.filters.iter().map(filter_words).collect::<Vec<_>>().join(join));
        } else if self.group.is_none() {
            parts.push("All rows".into());
        }
        for (column, desc) in &self.sorts {
            parts.push(format!("sort {column} {}", if *desc { "↓" } else { "↑" }));
        }
        if let Some(group) = &self.group {
            parts.push(format!("group {group}"));
        }
        if !self.order.is_empty() {
            parts.push("columns moved".into());
        }
        if !self.hidden.is_empty() {
            parts.push(format!("{} hidden", self.hidden.len()));
        }
        if !self.pinned.is_empty() {
            parts.push(format!("{} pinned", self.pinned.join(", ")));
        }
        parts.join(" · ")
    }

    /// The table query it shows, with `limit` (not part of a view).
    pub fn query(&self, limit: Option<usize>) -> TableQuery {
        TableQuery {
            filters: self.filters.clone(),
            any: self.any,
            sorts: self.sorts.clone(),
            limit,
            group: self.group.clone(),
            style: Default::default(),
        }
    }

    fn to_json(&self) -> Value {
        let state = TableState { filters: self.filters.clone(), any: self.any, sorts: self.sorts.clone(), limit: None, group: None };
        let mut v = json!({
            "query": state.to_line(),
            "pinned": self.pinned,
            "hidden": self.hidden,
            "order": self.order,
            "shown_at": self.shown_at.to_rfc3339(),
        });
        if let Some(group) = &self.group {
            v["group"] = json!(group);
        }
        v
    }

    fn from_json(v: &Value) -> Option<Self> {
        let state = TableState::from_line(v.get("query")?.as_str()?);
        let strings = |key: &str| -> Vec<String> {
            v.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
        };
        let shown_at = v
            .get("shown_at")
            .and_then(Value::as_str)
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&Local))
            .unwrap_or_else(Local::now);
        Some(Self {
            filters: state.filters,
            any: state.any,
            sorts: state.sorts,
            group: v.get("group").and_then(Value::as_str).filter(|g| !g.is_empty()).map(str::to_string),
            pinned: strings("pinned"),
            hidden: strings("hidden"),
            order: strings("order"),
            shown_at,
        })
    }
}

/// A filter as its pill reads: "qty = 2", "note is not null", "status is paid".
pub fn filter_words(f: &Filter) -> String {
    let op = f.op.label(f.kind());
    let value = f.value_label();
    if value.is_empty() { format!("{} {op}", f.column) } else { format!("{} {op} {value}", f.column) }
}

fn same_set<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

/// The key a table's views are kept under: its connection and schema.table.
pub fn table_key(connection: Uuid, schema: &str, table: &str) -> String {
    format!("{connection}:{schema}.{table}")
}

/// "now", "4 min ago", "2 h ago", "yesterday", "3 days ago": when a view was
/// last shown, as the list says it.
pub fn ago(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let secs = (now - at).num_seconds().max(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => match (now.date_naive() - at.date_naive()).num_days() {
            ..=1 => "yesterday".into(),
            n => format!("{n} days ago"),
        },
    }
}

/// Every table's recent views.
#[derive(Debug, Clone, Default)]
pub struct RecentViews {
    tables: BTreeMap<String, Vec<TableView>>,
}

impl RecentViews {
    /// A table's views, newest first.
    pub fn list(&self, key: &str) -> &[TableView] {
        self.tables.get(key).map_or(&[], Vec::as_slice)
    }

    /// A finished load of a new filter, sort or group: `view` goes to the
    /// top (a repeat moves there); the eleventh drops the oldest. Returns
    /// whether anything changed.
    pub fn record(&mut self, key: &str, mut view: TableView) -> bool {
        let views = self.tables.entry(key.to_string()).or_default();
        if views.first().is_some_and(|top| top.same(&view)) {
            views[0].shown_at = view.shown_at;
            return false;
        }
        views.retain(|v| !v.same(&view));
        view.shown_at = Local::now().max(view.shown_at);
        views.insert(0, view);
        views.truncate(KEPT);
        true
    }

    /// Pin, hide, unhide or move: the top entry changes in place (nothing
    /// loads). An entry it now repeats goes. Nothing when the table has none.
    pub fn update_top(&mut self, key: &str, edit: impl FnOnce(&mut TableView)) -> bool {
        let Some(views) = self.tables.get_mut(key) else { return false };
        let Some(top) = views.first_mut() else { return false };
        edit(top);
        let top = views.remove(0);
        views.retain(|v| !v.same(&top));
        views.insert(0, top);
        true
    }

    /// Showing listed view `ix` moves it to the top. Returns it.
    pub fn show(&mut self, key: &str, ix: usize) -> Option<TableView> {
        let views = self.tables.get_mut(key)?;
        if ix >= views.len() {
            return None;
        }
        let mut view = views.remove(ix);
        view.shown_at = Local::now();
        views.insert(0, view.clone());
        Some(view)
    }

    /// The view before (`back`) or after the one at `at` in the list, for
    /// ⌥⌘[ ⌥⌘]: back is older (further down), forward is newer.
    pub fn step(&self, key: &str, at: usize, back: bool) -> Option<usize> {
        let len = self.list(key).len();
        if back {
            (at + 1 < len).then_some(at + 1)
        } else {
            at.checked_sub(1)
        }
    }

    /// The file's JSON.
    pub fn to_json(&self) -> Value {
        let tables: serde_json::Map<String, Value> =
            self.tables.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), Value::Array(v.iter().map(TableView::to_json).collect()))).collect();
        json!({ "version": 1, "tables": tables })
    }

    /// Reads [`Self::to_json`]'s form; anything unreadable is skipped.
    pub fn from_json(v: &Value) -> Self {
        let mut tables = BTreeMap::new();
        if let Some(map) = v.get("tables").and_then(Value::as_object) {
            for (key, list) in map {
                let mut views: Vec<TableView> = Vec::new();
                for view in list.as_array().into_iter().flatten().filter_map(TableView::from_json) {
                    if !views.iter().any(|v| v.same(&view)) {
                        views.push(view);
                    }
                }
                views.truncate(KEPT);
                if !views.is_empty() {
                    tables.insert(key.clone(), views);
                }
            }
        }
        Self { tables }
    }

    /// Loads the file in `dir`; a missing or unreadable file is empty.
    pub fn load(dir: &Path) -> Self {
        let file = path(dir);
        let bytes = std::fs::read(&file);
        let whole = match &bytes {
            Ok(bytes) => reads_whole(bytes),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        jnana_db::files::note_read(&file, whole);
        bytes
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .map(|v| Self::from_json(&v))
            .unwrap_or_default()
    }

    /// Saves the file in `dir` (written beside, then renamed into place).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(std::io::Error::other)?;
        let file = path(dir);
        jnana_db::files::save(&file, reads_whole, || jnana_db::files::replace(&file, text.as_bytes()))
            .map_err(|e| std::io::Error::other(format!("{e:#}")))
    }
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Whether every view in the file is one this version reads.
fn reads_whole(bytes: &[u8]) -> bool {
    let Ok(file) = serde_json::from_slice::<Value>(bytes) else { return false };
    file.get("tables").and_then(Value::as_object).is_some_and(|tables| {
        tables.values().all(|list| list.as_array().is_some_and(|views| views.iter().all(|v| TableView::from_json(v).is_some())))
    })
}

/// Every table's views in the app, loaded from the settings folder on first
/// use (none in a headless test without a store).
struct RememberedViews {
    views: RecentViews,
    dir: Option<PathBuf>,
}

impl gpui_kit::Global for RememberedViews {}

fn remembered(cx: &mut gpui_kit::App) -> &mut RememberedViews {
    if !cx.has_global::<RememberedViews>() {
        let dir = cx.try_global::<jnana_ui::AppPrefs>().and_then(|p| p.store()).map(|s| s.dir().to_path_buf());
        let views = dir.as_deref().map(RecentViews::load).unwrap_or_default();
        cx.set_global(RememberedViews { views, dir });
    }
    cx.global_mut::<RememberedViews>()
}

/// A table's views, newest first.
pub(crate) fn listed(key: &str, cx: &mut gpui_kit::App) -> Vec<TableView> {
    remembered(cx).views.list(key).to_vec()
}

/// Changes the app's views and saves the file when `edit` says it changed
/// something. Best effort: a settings folder that can't be written only
/// means the views are gone after a restart.
pub(crate) fn change(cx: &mut gpui_kit::App, edit: impl FnOnce(&mut RecentViews) -> bool) {
    let this = remembered(cx);
    if edit(&mut this.views)
        && let Some(dir) = &this.dir
    {
        let _ = this.views.save(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::sql::FilterOp;

    fn view(filters: &[(&str, FilterOp, &str)], sort: Option<(&str, bool)>) -> TableView {
        TableView {
            filters: filters.iter().map(|(c, op, v)| Filter::new(*c, "int4", *op, *v)).collect(),
            sorts: sort.map(|(c, d)| vec![(c.to_string(), d)]).unwrap_or_default(),
            ..TableView::default()
        }
    }

    #[test]
    fn filters_are_a_set_and_columns_matter() {
        let a = view(&[("qty", FilterOp::Ge, "2"), ("id", FilterOp::Gt, "5")], None);
        let b = view(&[("id", FilterOp::Gt, "5"), ("qty", FilterOp::Ge, "2")], None);
        assert!(a.same(&b));
        let mut c = b.clone();
        c.hidden = vec!["note".into()];
        assert!(!a.same(&c));
        assert!(a.same_rows(&c), "only columns differ: nothing runs");
        assert_eq!(a.values_key(), c.values_key());
        let sorted = view(&[("qty", FilterOp::Ge, "2"), ("id", FilterOp::Gt, "5")], Some(("id", true)));
        assert!(!a.same_rows(&sorted));
        assert_eq!(a.values_key(), sorted.values_key(), "a sort keeps the values");
    }

    #[test]
    fn ten_newest_first_and_a_repeat_moves_up() {
        let mut views = RecentViews::default();
        let key = "k";
        for n in 0..12 {
            views.record(key, view(&[("id", FilterOp::Eq, &n.to_string())], None));
        }
        assert_eq!(views.list(key).len(), KEPT);
        assert_eq!(views.list(key)[0].filters[0].value, "11");
        assert_eq!(views.list(key)[9].filters[0].value, "2", "the oldest went");
        assert!(views.record(key, view(&[("id", FilterOp::Eq, "5")], None)));
        assert_eq!(views.list(key)[0].filters[0].value, "5");
        assert_eq!(views.list(key).len(), KEPT, "not listed twice");
        assert!(!views.record(key, view(&[("id", FilterOp::Eq, "5")], None)), "already on top");
    }

    #[test]
    fn columns_change_the_top_in_place() {
        let mut views = RecentViews::default();
        views.record("k", view(&[], None));
        views.record("k", view(&[("id", FilterOp::Eq, "1")], None));
        views.update_top("k", |v| v.pinned = vec!["id".into()]);
        assert_eq!(views.list("k").len(), 2);
        assert_eq!(views.list("k")[0].pinned, vec!["id".to_string()]);
        // Showing the other moves it up.
        let shown = views.show("k", 1).unwrap();
        assert!(shown.filters.is_empty());
        assert!(views.list("k")[0].filters.is_empty());
        assert_eq!(views.step("k", 0, true), Some(1));
        assert_eq!(views.step("k", 0, false), None);
        assert_eq!(views.step("k", 1, true), None);
    }

    #[test]
    fn summaries_read_like_the_bar() {
        let mut v = view(&[("qty", FilterOp::Ge, "2")], Some(("cart_id", false)));
        v.hidden = vec!["a".into(), "b".into()];
        v.pinned = vec!["id".into(), "note".into()];
        assert_eq!(v.summary(), "qty ≥ 2 · sort cart_id ↑ · 2 hidden · id, note pinned");
        assert_eq!(TableView::default().summary(), "All rows");
        let g = TableView { group: Some("qty".into()), ..TableView::default() };
        assert_eq!(g.summary(), "group qty");
    }

    #[test]
    fn round_trips_through_json_and_skips_junk() {
        let mut views = RecentViews::default();
        let mut v = view(&[("note", FilterOp::Contains, "a|b\"c")], Some(("id", true)));
        v.group = Some("qty".into());
        v.order = vec!["b".into(), "a".into()];
        views.record("c:s.t", v.clone());
        let back = RecentViews::from_json(&views.to_json());
        assert_eq!(back.list("c:s.t").len(), 1);
        assert!(back.list("c:s.t")[0].same(&v));
        assert_eq!(back.list("c:s.t")[0].group.as_deref(), Some("qty"));
        let junk = json!({ "tables": { "x": [1, { "nope": true }, { "query": "" }] } });
        assert_eq!(RecentViews::from_json(&junk).list("x").len(), 1, "only the readable one");
    }

    #[test]
    fn saved_and_loaded_from_the_settings_folder() {
        let dir = std::env::temp_dir().join(format!("jnana-views-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(RecentViews::load(&dir).list("k").is_empty(), "no file is empty");
        let mut views = RecentViews::default();
        views.record("k", view(&[("id", FilterOp::Eq, "1")], None));
        views.save(&dir).unwrap();
        assert_eq!(RecentViews::load(&dir).list("k").len(), 1);
        std::fs::write(dir.join(FILE_NAME), "not json").unwrap();
        assert!(RecentViews::load(&dir).list("k").is_empty(), "unreadable is empty");
    }

    #[test]
    fn ages_read_simply() {
        let now = Local::now();
        assert_eq!(ago(now, now), "now");
        assert_eq!(ago(now - chrono::Duration::minutes(4), now), "4 min ago");
        assert_eq!(ago(now - chrono::Duration::hours(2), now), "2 h ago");
    }
}
