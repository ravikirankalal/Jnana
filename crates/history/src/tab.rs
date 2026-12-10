//! The history tab's state: what it loaded from the store, the filters, the
//! timeline, the selection and Compare. Every store read runs off the UI
//! thread; a reply that arrives after a newer request is dropped.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local};
use gpui_kit::component::input::EditorState;
use gpui_kit::component::table::TableState;
use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, ListAlignment, ListState,
    SharedString, Subscription, Task, Window, px,
};
use jnana_db::ResultSet;
use jnana_db::history::{
    History, HistoryRunId, KeepResultsChange, KeyRule, QueryKey, QuerySummary, ResultId, RunFilter, RunRecord, SourceKind,
    StatusFilter, Streak, change_summary, diff_results_by,
};
use jnana_query::{FormatOptions, ResultsGrid, TextFormat};
use uuid::Uuid;

use crate::compare::{self, CellCompare, MessageLine, RowCompare, Shape, TableDiff, TrendPoint};
use crate::diff_grid::{DiffGrid, Side, SideGrid};
use crate::filter::{Filters, TimeRange, offered_sources};
use crate::text;
use crate::timeline::{self, ChangeLine, Item, Marker};

/// Runs read per page.
pub(crate) const PAGE: usize = 200;
/// Change lines computed per load for runs that recorded none: each needs
/// both results.
const MAX_CHANGE_LINES: usize = 100;
/// What [`RunRecord::change`] says when the result did not change.
const NO_CHANGE: &str = "No change";
/// After the store reports a change, wait for the writer's batch.
const SETTLE: Duration = Duration::from_millis(250);

/// What the tab tells its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryTabEvent {
    /// The query's text came (from the store or [`HistoryTab::set_sql`]).
    TitleChanged,
    /// "Open in new query tab": the SQL, copied out.
    OpenInQueryTab { connection: Uuid, sql: String },
}

/// Runs counted for the filter menus, each with the other filters applied.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Counts {
    /// Every run of the query.
    pub total: u64,
    /// The runs the filters let through.
    pub matching: u64,
    pub sources: HashMap<SourceKind, u64>,
    /// All time, Today, Last 7 days.
    pub times: [u64; 3],
    /// All, Ok, Error.
    pub outcomes: [u64; 3],
}

/// One read of the store.
struct Loaded {
    summary: Option<QuerySummary>,
    runs: Vec<RunRecord>,
    next: Option<HistoryRunId>,
    counts: Counts,
    /// The last group's whole streak when the page cut it.
    streak: Option<(HistoryRunId, Streak)>,
    /// Distinct results the query's runs kept.
    kept: u64,
    /// A cell query's value per run.
    cells: HashMap<HistoryRunId, Option<String>>,
    /// The connection's Keep results switch changes over the listed runs.
    keep_changes: Vec<KeepResultsChange>,
}

fn with_sources(f: &RunFilter, sources: Option<Vec<SourceKind>>) -> RunFilter {
    RunFilter { sources, ..f.clone() }
}

fn load(
    history: &History,
    connection: Uuid,
    key: QueryKey,
    filters: &Filters,
    limit: usize,
    now: DateTime<Local>,
) -> anyhow::Result<Loaded> {
    let filter = filters.run_filter(now);
    let summary = history.query(key)?;
    let page = history.runs(key, &filter, None, limit)?;
    let mut counts = Counts { total: history.count_runs(key, &RunFilter::default())?, ..Counts::default() };
    counts.matching = history.count_runs(key, &filter)?;
    for kind in SourceKind::ALL {
        // An import is not a run: "Not run yet" counts the query's one
        // import while it has no run.
        let n = match kind {
            SourceKind::Imported => u64::from(summary.as_ref().is_some_and(|s| s.imported.is_some() && s.run_count == 0)),
            _ => history.count_runs(key, &with_sources(&filter, Some(vec![kind])))?,
        };
        counts.sources.insert(kind, n);
    }
    for (i, time) in TimeRange::PRESETS.into_iter().enumerate() {
        let (since, until) = time.bounds(now);
        counts.times[i] = history.count_runs(key, &RunFilter { since, until, ..filter.clone() })?;
    }
    for (i, status) in crate::filter::OUTCOMES.into_iter().enumerate() {
        counts.outcomes[i] = history.count_runs(key, &RunFilter { status, ..filter.clone() })?;
    }
    let streak = match (page.next, timeline::groups(&page.runs).last()) {
        (Some(_), Some(last)) if page.runs[last.end - 1].result.result().is_some() => {
            let newest = page.runs[last.start].id;
            history.result_streak(page.runs[last.end - 1].id, &filter)?.map(|s| (newest, s))
        }
        _ => None,
    };
    let kept = history.kept_results(key)?;
    let cells = history.cell_series(key, &filter)?.into_iter().map(|(id, _, value)| (id, value)).collect();
    // Markers among the listed runs: from the oldest listed run when older
    // runs are left to read, else from the start.
    let since = page.next.and_then(|_| page.runs.last().map(|r| r.at));
    let keep_changes = history.keep_results_changes(connection, since, None)?;
    Ok(Loaded { summary, runs: page.runs, next: page.next, counts, streak, kept, cells, keep_changes })
}

/// The selected run's pane.
pub(crate) struct SingleView {
    pub run: HistoryRunId,
    /// The kept result's grid, once read (`None` meanwhile or without one).
    pub table: Option<Entity<TableState<ResultsGrid>>>,
    /// Reading the result failed or it is gone.
    pub missing: bool,
    _task: Option<Task<()>>,
}

/// Two runs compared.
pub(crate) struct CompareView {
    pub a: RunRecord,
    pub b: RunRecord,
    pub shape: Option<Shape>,
    pub body: CompareBody,
    _task: Option<Task<()>>,
}

pub(crate) enum CompareBody {
    Loading,
    Cell { cell: CellCompare, trend: Vec<TrendPoint> },
    Row { row: RowCompare, show_same: bool },
    Table(TableCompare),
    Message(Vec<MessageLine>),
}

pub(crate) struct TableCompare {
    pub diff: Arc<TableDiff>,
    pub a: Arc<ResultSet>,
    pub b: Arc<ResultSet>,
    pub grid: Entity<TableState<DiffGrid>>,
    pub side: Option<(Entity<TableState<SideGrid>>, Entity<TableState<SideGrid>>)>,
    pub only_changes: bool,
}

pub(crate) enum View {
    Empty,
    Single(SingleView),
    Compare(CompareView),
}

pub struct HistoryTab {
    pub(crate) connection: Uuid,
    pub(crate) key: QueryKey,
    pub(crate) history: Option<Arc<History>>,
    /// The text opened with ([`Self::set_sql`]), shown while the store has none.
    pub(crate) opened_sql: Option<String>,
    pub(crate) summary: Option<QuerySummary>,
    /// The query text, read-only, highlighted.
    pub(crate) editor: Entity<EditorState>,
    /// What the editor shows (it is set while rendering, which has the window).
    pub(crate) editor_text: String,
    /// Newest first.
    pub(crate) runs: Vec<RunRecord>,
    pub(crate) next_page: Option<HistoryRunId>,
    /// The first read came back.
    pub(crate) loaded: bool,
    pub(crate) load_error: Option<String>,
    pub(crate) counts: Counts,
    pub(crate) filters: Filters,
    pub(crate) items: Vec<Item>,
    pub(crate) list: ListState,
    pub(crate) toggled: HashMap<HistoryRunId, bool>,
    pub(crate) show_all: HashSet<HistoryRunId>,
    pub(crate) changes: HashMap<HistoryRunId, ChangeLine>,
    /// Change texts already computed, by (older, newer) result.
    change_texts: HashMap<(ResultId, ResultId), String>,
    pub(crate) streaks: HashMap<HistoryRunId, (u64, DateTime<Local>, DateTime<Local>)>,
    pub(crate) markers: Vec<Marker>,
    /// Distinct results the query's runs kept (the meta line).
    pub(crate) kept: u64,
    /// A cell query's value per listed run (run rows and group subs).
    pub(crate) cells: HashMap<HistoryRunId, Option<String>>,
    pub(crate) selected: Option<HistoryRunId>,
    /// "Pick a run to compare with …": the run picked first.
    pub(crate) picking: Option<HistoryRunId>,
    pub(crate) view: View,
    /// The selected run's result is read on the next frame (it needs the window).
    pub(crate) pending_single: bool,
    /// Table compare: one grid with the diff, or the two runs side by side.
    pub(crate) side_by_side: bool,
    /// Between dates: the picker shown under the Time chip.
    pub(crate) dates: Entity<DatePickerState>,
    pub(crate) choosing_dates: bool,
    pub(crate) exporting: bool,
    /// Copy's "Copied" note.
    pub(crate) copied: Option<&'static str>,
    pub(crate) focus_handle: FocusHandle,
    generation: u64,
    load_task: Option<Task<()>>,
    changes_task: Option<Task<()>>,
    copied_task: Option<Task<()>>,
    _watch: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HistoryTabEvent> for HistoryTab {}

impl Focusable for HistoryTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryTab {
    /// The history of `key` on `connection`, read from the app's store.
    pub fn new(connection: Uuid, key: QueryKey, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let history = jnana_connections::StatementLog::global(cx).read(cx).history();
        Self::with_history(history, connection, key, window, cx)
    }

    /// [`Self::new`] on a given store (tests open their own).
    pub fn with_history(history: Option<Arc<History>>, connection: Uuid, key: QueryKey, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(true).soft_wrap(true).folding(false));
        let dates = cx.new(|cx| DatePickerState::range(window, cx));
        let subscriptions = vec![
            cx.subscribe(&dates, |this, _, event: &DatePickerEvent, cx| {
                let DatePickerEvent::Change(value) = event;
                let (Some(a), Some(b)) = (value.start(), value.end()) else { return };
                let a = chrono::NaiveDate::from_ymd_opt(a.year() as i32, a.month() as u32, a.day() as u32);
                let b = chrono::NaiveDate::from_ymd_opt(b.year() as i32, b.month() as u32, b.day() as u32);
                let (Some(a), Some(b)) = (a, b) else { return };
                this.choosing_dates = false;
                this.set_time(TimeRange::Between(a, b), cx);
            }),
            // Preferences › Clear history, once the clear has committed.
            cx.observe_global::<jnana_ui::HistoryCleared>(|this, cx| {
                if jnana_ui::HistoryCleared::global(cx).covers(this.connection) {
                    this.history_cleared(cx);
                }
            }),
        ];
        let mut tab = Self {
            connection,
            key,
            history,
            opened_sql: None,
            summary: None,
            editor,
            editor_text: String::new(),
            runs: Vec::new(),
            next_page: None,
            loaded: false,
            load_error: None,
            counts: Counts::default(),
            filters: Filters::default(),
            items: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            toggled: HashMap::new(),
            show_all: HashSet::new(),
            changes: HashMap::new(),
            change_texts: HashMap::new(),
            streaks: HashMap::new(),
            markers: Vec::new(),
            kept: 0,
            cells: HashMap::new(),
            selected: None,
            picking: None,
            view: View::Empty,
            pending_single: false,
            side_by_side: false,
            dates,
            choosing_dates: false,
            exporting: false,
            copied: None,
            focus_handle: cx.focus_handle(),
            generation: 0,
            load_task: None,
            changes_task: None,
            copied_task: None,
            _watch: None,
            _subscriptions: subscriptions,
        };
        tab.watch(cx);
        tab.reload(cx);
        tab
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn key(&self) -> QueryKey {
        self.key
    }

    /// Phase 15c/15g: connection `from` was merged into `to`, and
    /// `History::move_connection` already moved its rows. The tab shows
    /// the same query on `to` (its key rekeyed the way the move did, so
    /// the dropped connection's runs are there too) and reloads. Also used
    /// with the ids swapped on Undo. False for a tab not on `from`.
    pub fn move_connection(&mut self, from: Uuid, to: Uuid, cx: &mut Context<Self>) -> bool {
        if self.connection != from || from == to {
            return false;
        }
        let engine = {
            let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
            registry.profile(to).or_else(|| registry.profile(from)).map(|p| p.engine)
        };
        if let Some(engine) = engine {
            self.key = QueryKey::moved(self.sql(), engine, from, to, self.key);
        }
        self.connection = to;
        cx.emit(HistoryTabEvent::TitleChanged);
        self.reload(cx);
        true
    }

    /// The query's text: the store's (its most recent original text), else
    /// the text the tab was opened with.
    pub fn sql(&self) -> &str {
        match &self.summary {
            Some(s) if !s.text.trim().is_empty() => &s.text,
            _ => self.opened_sql.as_deref().unwrap_or(""),
        }
    }

    /// The tab's label: "Results · " and the query's first words.
    pub fn title(&self) -> SharedString {
        let sql = self.sql();
        if let Some(name) = self.summary.as_ref().and_then(|s| s.name.as_deref()) {
            return text::title_of_named(name).into();
        }
        if sql.trim().is_empty() { "Result history".into() } else { text::title_of(sql).into() }
    }

    /// "Result history: " and the full SQL on one line.
    pub fn tooltip(&self) -> SharedString {
        format!("Result history: {}", self.sql().split_whitespace().collect::<Vec<_>>().join(" ")).into()
    }

    /// The SQL to show while the store has no text (the query never ran).
    pub fn set_sql(&mut self, sql: String, cx: &mut Context<Self>) {
        let before = self.title();
        self.opened_sql = Some(sql);
        if self.title() != before {
            cx.emit(HistoryTabEvent::TitleChanged);
        }
        cx.notify();
    }

    /// Runs read so far (newest first).
    pub fn runs(&self) -> &[RunRecord] {
        &self.runs
    }

    /// The timeline's rows.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn selected(&self) -> Option<HistoryRunId> {
        self.selected
    }

    pub fn is_comparing(&self) -> bool {
        matches!(self.view, View::Compare(_))
    }

    pub fn is_picking(&self) -> bool {
        self.picking.is_some()
    }

    /// The compare's A and B (older first) and its shape, once known.
    pub fn compared(&self) -> Option<(HistoryRunId, HistoryRunId, Option<Shape>)> {
        match &self.view {
            View::Compare(c) => Some((c.a.id, c.b.id, c.shape)),
            _ => None,
        }
    }

    /// The first read came back.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub(crate) fn run(&self, id: HistoryRunId) -> Option<&RunRecord> {
        self.runs.iter().find(|r| r.id == id)
    }

    pub(crate) fn connection_name(&self, cx: &App) -> String {
        jnana_connections::ConnectionRegistry::global(cx)
            .read(cx)
            .profile(self.connection)
            .map(|p| p.display_name())
            .unwrap_or_else(|| "this connection".into())
    }

    // -----------------------------------------------------------------------
    // Reading the store
    // -----------------------------------------------------------------------

    /// Reloads when the store changes (a new run of any query, pruning).
    fn watch(&mut self, cx: &mut Context<Self>) {
        let Some(history) = self.history.clone() else { return };
        let mut changes = history.changes();
        self._watch = Some(cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                cx.background_executor().timer(SETTLE).await;
                changes.borrow_and_update();
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    /// Stops following the store's changes. The store's writer thread wakes
    /// the watch from its own thread, which GPUI's deterministic test
    /// scheduler rejects, so a test that writes after the tab opened turns
    /// it off first.
    #[cfg(test)]
    pub(crate) fn stop_watching(&mut self) {
        self._watch = None;
    }

    /// The store was cleared (Preferences › Clear history, for this
    /// connection or for all): forgets every run, result and change line
    /// read so far, closes Compare and reads again with the filters kept.
    /// With no runs left the tab shows its empty state with the query's
    /// text; runs recorded since show as usual.
    pub fn history_cleared(&mut self, cx: &mut Context<Self>) {
        // The text stays: the store forgets the query along with its runs.
        if self.opened_sql.is_none() && !self.sql().trim().is_empty() {
            self.opened_sql = Some(self.sql().to_string());
        }
        self.runs.clear();
        self.next_page = None;
        self.kept = 0;
        self.cells.clear();
        self.markers.clear();
        self.changes.clear();
        self.change_texts.clear();
        self.changes_task = None;
        self.streaks.clear();
        self.toggled.clear();
        self.show_all.clear();
        self.selected = None;
        self.picking = None;
        self.view = View::Empty;
        self.pending_single = false;
        self.rebuild(cx);
        self.read(PAGE, cx);
    }

    /// Reads the runs the filters let through (as many as are shown, at
    /// least a page), the counts and the query's summary.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.read(self.runs.len().max(PAGE), cx);
    }

    fn read(&mut self, limit: usize, cx: &mut Context<Self>) {
        let Some(history) = self.history.clone() else {
            self.loaded = true;
            cx.notify();
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        let (connection, key, filters) = (self.connection, self.key, self.filters.clone());
        let work = cx.background_spawn(async move { load(&history, connection, key, &filters, limit, Local::now()) });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let loaded = work.await;
            _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.apply(loaded, cx);
                }
            });
        }));
    }

    /// "Show older runs": the next page.
    pub(crate) fn load_older(&mut self, cx: &mut Context<Self>) {
        if self.next_page.is_some() {
            self.read(self.runs.len() + PAGE, cx);
        }
    }

    fn apply(&mut self, loaded: anyhow::Result<Loaded>, cx: &mut Context<Self>) {
        self.loaded = true;
        self.load_task = None;
        let loaded = match loaded {
            Ok(l) => l,
            Err(e) => {
                self.load_error = Some(format!("{e:#}"));
                cx.notify();
                return;
            }
        };
        self.load_error = None;
        let before = self.title();
        self.summary = loaded.summary;
        if self.title() != before {
            cx.emit(HistoryTabEvent::TitleChanged);
        }
        self.runs = loaded.runs;
        self.next_page = loaded.next;
        self.counts = loaded.counts;
        self.streaks = loaded.streak.map(|(id, s)| (id, (s.count, s.from, s.to))).into_iter().collect();
        self.kept = loaded.kept;
        self.cells = loaded.cells;
        let name = self.connection_name(cx);
        let now = Local::now();
        self.markers = loaded.keep_changes.iter().map(|c| text::keep_results_marker(c.keep, c.at, &name, now)).collect();
        // Keep the selection while its run is listed; else the newest run.
        if self.selected.is_none_or(|id| self.run(id).is_none()) {
            self.selected = self.runs.first().map(|r| r.id);
            self.show_selected(cx);
        } else if let View::Single(v) = &self.view
            && Some(v.run) != self.selected
        {
            self.show_selected(cx);
        }
        self.rebuild(cx);
        self.compute_changes(cx);
        cx.notify();
    }

    /// Rebuilds the timeline's rows from what is loaded.
    pub(crate) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let mut reveal: Vec<HistoryRunId> = self.selected.into_iter().collect();
        if let View::Compare(c) = &self.view {
            reveal.extend([c.a.id, c.b.id]);
        }
        let input = timeline::Inputs {
            runs: &self.runs,
            streaks: self.streaks.clone(),
            toggled: &self.toggled,
            show_all: &self.show_all,
            reveal: &reveal,
            changes: &self.changes,
            markers: &self.markers,
            cells: &self.cells,
            filtered: self.filters.is_filtered(),
            imported: self.import_row(),
        };
        self.items = timeline::build(&input, Local::now());
        self.list.reset(self.items.len());
        cx.notify();
    }

    /// The import's timeline row, once the oldest run is read and while the
    /// filters show it.
    fn import_row(&self) -> Option<String> {
        let from = self.imported()?;
        let now = Local::now();
        let offers = self.offered_sources().contains(&SourceKind::Imported);
        let ran = self.summary.as_ref().is_some_and(|s| s.run_count > 0);
        let row = if ran { text::imported_row(from, now) } else { text::imported_not_run(from) };
        (self.next_page.is_none() && self.filters.shows_import(from.at, now, offers)).then_some(row)
    }

    /// The change lines: the newer run's recorded change ([`RunRecord::change`]).
    /// Runs recorded before it was (history imported from before phase 7)
    /// have none: their two results are read and compared off the UI
    /// thread, and texts already known are not computed again.
    fn compute_changes(&mut self, cx: &mut Context<Self>) {
        let Some(history) = self.history.clone() else { return };
        let pairs: Vec<_> = timeline::change_pairs(&self.runs).into_iter().collect();
        let mut known = HashMap::new();
        let mut wanted = Vec::new();
        for (older, newer, old_result, new_result) in pairs {
            match self.run(newer).and_then(|r| r.change.as_deref()) {
                Some(NO_CHANGE) => continue,
                Some(text) => {
                    known.insert(newer, ChangeLine { older, newer, text: text.to_string() });
                    continue;
                }
                None if wanted.len() >= MAX_CHANGE_LINES => continue,
                None => {}
            }
            match self.change_texts.get(&(old_result, new_result)) {
                Some(text) => {
                    known.insert(newer, ChangeLine { older, newer, text: text.clone() });
                }
                None => wanted.push((older, newer, old_result, new_result)),
            }
        }
        self.changes = known;
        if wanted.is_empty() {
            self.rebuild(cx);
            return;
        }
        let generation = self.generation;
        let work = cx.background_spawn(async move {
            let mut results: HashMap<ResultId, Option<ResultSet>> = HashMap::new();
            let mut out = Vec::new();
            for (older, newer, a, b) in wanted {
                for id in [a, b] {
                    if !results.contains_key(&id) {
                        results.insert(id, history.result(id).ok().flatten());
                    }
                }
                if let (Some(Some(ra)), Some(Some(rb))) = (results.get(&a), results.get(&b)) {
                    let text = change_summary(ra, rb, &KeyRule::None);
                    if text != NO_CHANGE {
                        out.push((older, newer, a, b, text));
                    }
                }
            }
            out
        });
        self.changes_task = Some(cx.spawn(async move |this, cx| {
            let lines = work.await;
            _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                for (older, newer, a, b, text) in lines {
                    this.change_texts.insert((a, b), text.clone());
                    this.changes.insert(newer, ChangeLine { older, newer, text });
                }
                this.rebuild(cx);
            });
        }));
        self.rebuild(cx);
    }

    // -----------------------------------------------------------------------
    // Filters
    // -----------------------------------------------------------------------

    pub(crate) fn offered_sources(&self) -> Vec<SourceKind> {
        let not_run_yet = self.imported().is_some() && self.summary.as_ref().is_some_and(|s| s.run_count == 0);
        offered_sources(self.counts.sources.get(&SourceKind::Unknown).copied().unwrap_or(0), not_run_yet)
    }

    /// The script the statement was known from before it ran here, if any.
    pub fn imported(&self) -> Option<&jnana_db::history::ImportedFrom> {
        self.summary.as_ref().and_then(|s| s.imported.as_ref())
    }

    pub(crate) fn toggle_source(&mut self, kind: SourceKind, cx: &mut Context<Self>) {
        let offered = self.offered_sources();
        self.filters.toggle_source(kind, &offered);
        self.filters_changed(cx);
    }

    pub(crate) fn set_time(&mut self, time: TimeRange, cx: &mut Context<Self>) {
        self.filters.time = time;
        self.filters_changed(cx);
    }

    pub(crate) fn set_outcome(&mut self, outcome: StatusFilter, cx: &mut Context<Self>) {
        self.filters.outcome = outcome;
        self.filters_changed(cx);
    }

    pub fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters = Filters::default();
        self.filters_changed(cx);
    }

    /// Sets the filters at once (tests, restoring).
    pub fn set_filters(&mut self, filters: Filters, cx: &mut Context<Self>) {
        self.filters = filters;
        self.filters_changed(cx);
    }

    pub fn filters(&self) -> &Filters {
        &self.filters
    }

    fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.read(PAGE, cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Timeline
    // -----------------------------------------------------------------------

    pub(crate) fn toggle_group(&mut self, id: HistoryRunId, cx: &mut Context<Self>) {
        let open = self.items.iter().any(|i| matches!(i, Item::Group { id: g, open: true, .. } if *g == id));
        self.toggled.insert(id, !open);
        self.rebuild(cx);
    }

    pub(crate) fn show_more(&mut self, group: HistoryRunId, cx: &mut Context<Self>) {
        self.show_all.insert(group);
        self.rebuild(cx);
    }

    /// A click on a run: picks it for Compare while picking, else selects it.
    pub fn click_run(&mut self, id: HistoryRunId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(first) = self.picking {
            if first != id {
                self.picking = None;
                self.compare(first, id, window, cx);
            }
            return;
        }
        self.select(id, window, cx);
    }

    /// Shows run `id` (closing a compare).
    pub fn select(&mut self, id: HistoryRunId, window: &mut Window, cx: &mut Context<Self>) {
        if self.run(id).is_none() {
            return;
        }
        self.selected = Some(id);
        self.show_selected_in(window, cx);
        self.rebuild(cx);
        if let Some(ix) = self.items.iter().position(|i| matches!(i, Item::Run { index, .. } if self.runs[*index].id == id)) {
            self.list.scroll_to_reveal_item(ix);
        }
    }

    /// ↑ ↓: the run above or below the selection among the runs shown.
    pub fn select_step(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let visible = timeline::visible_runs(&self.items);
        if visible.is_empty() {
            return;
        }
        let at = self.selected.and_then(|id| visible.iter().position(|&i| self.runs[i].id == id));
        let next = match at {
            None => 0,
            Some(i) if down => (i + 1).min(visible.len() - 1),
            Some(i) => i.saturating_sub(1),
        };
        let id = self.runs[visible[next]].id;
        if self.picking.is_none() {
            self.select(id, window, cx);
        }
    }

    // -----------------------------------------------------------------------
    // The selected run
    // -----------------------------------------------------------------------

    fn show_selected(&mut self, cx: &mut Context<Self>) {
        // A table needs the window: the next frame builds it (see `render`).
        let Some(id) = self.selected else {
            self.view = View::Empty;
            return;
        };
        if matches!(&self.view, View::Compare(_)) {
            return;
        }
        self.view = View::Single(SingleView { run: id, table: None, missing: false, _task: None });
        self.pending_single = true;
        cx.notify();
    }

    fn show_selected_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = View::Empty;
        self.show_selected(cx);
        self.load_single(window, cx);
    }

    /// Reads the selected run's kept result and builds its grid.
    pub(crate) fn load_single(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_single = false;
        let View::Single(view) = &mut self.view else { return };
        let Some(run) = self.runs.iter().find(|r| r.id == view.run) else { return };
        let (Some(result), Some(history)) = (run.result.result(), self.history.clone()) else { return };
        let id = view.run;
        let work = cx.background_spawn(async move { history.result(result).ok().flatten() });
        view._task = Some(cx.spawn_in(window, async move |this, cx| {
            let rs = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                let View::Single(view) = &mut this.view else { return };
                if view.run != id {
                    return;
                }
                match rs {
                    Some(rs) => {
                        let grid = ResultsGrid::new(rs, window, cx);
                        view.table = Some(cx.new(|cx| {
                            TableState::new(grid, window, cx)
                                .cell_selectable(true)
                                .row_selectable(true)
                                .col_movable(false)
                                .col_selectable(false)
                                .sortable(true)
                        }));
                    }
                    None => view.missing = true,
                }
                view._task = None;
                cx.notify();
            });
        }));
    }

    /// The group (by its newest run) that holds run `id`, when it holds more
    /// than one run.
    pub(crate) fn group_of(&self, id: HistoryRunId) -> Option<HistoryRunId> {
        let at = self.runs.iter().position(|r| r.id == id)?;
        timeline::groups(&self.runs).into_iter().find(|g| g.contains(&at) && g.len() > 1).map(|g| self.runs[g.start].id)
    }

    /// The run before the selected one whose kept result differs: "Compare
    /// with the previous result".
    pub(crate) fn previous_result(&self, id: HistoryRunId) -> Option<HistoryRunId> {
        let at = self.runs.iter().position(|r| r.id == id)?;
        let result = self.runs[at].result.result()?;
        self.runs[at + 1..].iter().find(|r| r.result.result().is_some_and(|x| x != result)).map(|r| r.id)
    }

    /// Whether `id`'s result is the oldest kept result of the listing.
    pub(crate) fn is_first_result(&self, id: HistoryRunId) -> bool {
        self.next_page.is_none() && self.run(id).is_some_and(|r| r.result.result().is_some()) && self.previous_result(id).is_none() && {
            let result = self.run(id).and_then(|r| r.result.result());
            self.runs.iter().rev().find(|r| r.result.result().is_some()).and_then(|r| r.result.result()) == result
        }
    }

    // -----------------------------------------------------------------------
    // Compare
    // -----------------------------------------------------------------------

    /// "Compare with…": the next run picked is compared with the selection.
    pub fn start_picking(&mut self, cx: &mut Context<Self>) {
        let from = match &self.view {
            View::Compare(c) => Some(c.b.id),
            _ => self.selected,
        };
        self.picking = from;
        cx.notify();
    }

    /// Compares two runs, the older as A.
    pub fn compare(&mut self, x: HistoryRunId, y: HistoryRunId, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(rx), Some(ry)) = (self.run(x).cloned(), self.run(y).cloned()) else { return };
        let (a, b) = {
            let (a, b) = compare::older_first(&rx, &ry);
            (a.clone(), b.clone())
        };
        self.picking = None;
        self.selected = Some(b.id);
        let history = self.history.clone();
        let (ra, rb) = (a.result.result(), b.result.result());
        let now = Local::now();
        let key = self.key;
        let (ac, bc) = (a.clone(), b.clone());
        let work = cx.background_spawn(async move {
            let read = |id: Option<ResultId>| id.zip(history.as_ref()).and_then(|(id, h)| h.result(id).ok().flatten());
            let (rsa, rsb) = (read(ra), read(rb));
            let shape = compare::compare_shape(rsa.as_ref(), rsb.as_ref());
            match (shape, rsa, rsb) {
                (Shape::Message, ..) => Computed::Message(compare::message_compare(&ac, &bc, now)),
                (Shape::Cell, Some(rsa), Some(rsb)) => {
                    // The value across every run of the query that kept one
                    // cell, read without opening the results.
                    let series = history.as_ref().and_then(|h| h.cell_series(key, &RunFilter::default()).ok()).unwrap_or_default();
                    Computed::Cell(compare::cell_compare(&rsa, &rsb), compare::trend_points(series))
                }
                (Shape::Row, Some(rsa), Some(rsb)) => Computed::Row(compare::row_compare(&rsa, &rsb)),
                (_, Some(rsa), Some(rsb)) => {
                    // Rows aligned by the newer run's recorded key.
                    let diff = diff_results_by(&rsa, &rsb, &bc.key);
                    let table = TableDiff::new(&rsa, &rsb, &diff, &bc.key);
                    Computed::Table(Arc::new(table), Arc::new(rsa), Arc::new(rsb))
                }
                _ => Computed::Message(compare::message_compare(&ac, &bc, now)),
            }
        });
        let (aid, bid) = (a.id, b.id);
        let task = cx.spawn_in(window, async move |this, cx| {
            let computed = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                let View::Compare(view) = &mut this.view else { return };
                if (view.a.id, view.b.id) != (aid, bid) {
                    return;
                }
                let side_by_side = this.side_by_side;
                let View::Compare(view) = &mut this.view else { return };
                let (shape, body) = match computed {
                    Computed::Message(lines) => (Shape::Message, CompareBody::Message(lines)),
                    Computed::Cell(cell, trend) => (Shape::Cell, CompareBody::Cell { cell, trend }),
                    Computed::Row(row) => (Shape::Row, CompareBody::Row { row, show_same: false }),
                    Computed::Table(diff, a, b) => {
                        let grid = DiffGrid::new(diff.clone(), a.clone(), b.clone(), false, window);
                        let grid = cx.new(|cx| TableState::new(grid, window, cx).row_selectable(true).col_movable(false).sortable(false));
                        let mut table = TableCompare { diff, a, b, grid, side: None, only_changes: false };
                        if side_by_side {
                            table.side = Some(side_grids(&table, window, cx));
                        }
                        (Shape::Table, CompareBody::Table(table))
                    }
                };
                view.shape = Some(shape);
                view.body = body;
                view._task = None;
                cx.notify();
            });
        });
        self.view = View::Compare(CompareView { a, b, shape: None, body: CompareBody::Loading, _task: Some(task) });
        self.rebuild(cx);
        cx.notify();
    }

    /// Closes the compare: the selected run shows again.
    pub fn close_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_comparing() {
            return;
        }
        self.view = View::Empty;
        self.show_selected_in(window, cx);
        self.rebuild(cx);
    }

    /// Esc: cancels picking, else closes the compare, else the date picker.
    /// `false` when there was nothing to dismiss.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picking.take().is_some() {
            cx.notify();
            true
        } else if self.is_comparing() {
            self.close_compare(window, cx);
            true
        } else if self.choosing_dates {
            self.choosing_dates = false;
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(crate) fn set_only_changes(&mut self, only: bool, cx: &mut Context<Self>) {
        let View::Compare(CompareView { body: CompareBody::Table(t), .. }) = &mut self.view else { return };
        t.only_changes = only;
        t.grid.update(cx, |g, cx| {
            g.delegate_mut().set_only_changes(only);
            cx.notify();
        });
        if let Some((a, b)) = &t.side {
            for g in [a, b] {
                g.update(cx, |g, cx| {
                    g.delegate_mut().set_only_changes(only);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn set_side_by_side(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.side_by_side = on;
        if let View::Compare(CompareView { body: CompareBody::Table(t), .. }) = &mut self.view
            && on
            && t.side.is_none()
        {
            let grids = side_grids(t, window, cx);
            t.side = Some(grids);
        }
        cx.notify();
    }

    pub(crate) fn toggle_show_same(&mut self, cx: &mut Context<Self>) {
        if let View::Compare(CompareView { body: CompareBody::Row { show_same, .. }, .. }) = &mut self.view {
            *show_same = !*show_same;
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Copy, export, open
    // -----------------------------------------------------------------------

    pub fn open_in_query_tab(&mut self, cx: &mut Context<Self>) {
        let sql = self.sql().to_string();
        if !sql.trim().is_empty() {
            cx.emit(HistoryTabEvent::OpenInQueryTab { connection: self.connection, sql });
        }
    }

    pub(crate) fn copy_sql(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.sql().to_string()));
        self.note_copied("Copied SQL", cx);
    }

    /// Copy (⇧⌘C): the shown result as tab-separated text (the table
    /// compare's grid as shown), or the error.
    pub fn copy_result(&mut self, cx: &mut Context<Self>) {
        let text = match &self.view {
            View::Single(v) => match &v.table {
                Some(table) => Some(table.read(cx).delegate().export_rows().render(TextFormat::Tsv, &FormatOptions::default())),
                None => self.run(v.run).filter(|r| !r.ok).map(|r| r.error.as_ref().map_or_else(|| r.summary.clone(), |e| e.text.clone())),
            },
            View::Compare(c) => match &c.body {
                CompareBody::Table(t) => Some(t.grid.read(cx).delegate().to_tsv()),
                CompareBody::Cell { cell, .. } => Some(format!(
                    "{}\tA\tB\n\t{}\t{}",
                    cell.column,
                    cell.a.as_deref().unwrap_or("NULL"),
                    cell.b.as_deref().unwrap_or("NULL")
                )),
                CompareBody::Row { row, .. } => Some(
                    std::iter::once("Column\tA\tB\tChange".to_string())
                        .chain(row.fields.iter().map(|f| {
                            format!("{}\t{}\t{}\t{}", f.column, f.a.as_deref().unwrap_or(""), f.b.as_deref().unwrap_or(""), f.change)
                        }))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                CompareBody::Message(lines) => Some(
                    std::iter::once("\tA\tB".to_string())
                        .chain(lines.iter().map(|l| format!("{}\t{}\t{}", l.label, l.a, l.b)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                CompareBody::Loading => None,
            },
            View::Empty => None,
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.note_copied("Copied", cx);
        }
    }

    /// ⌘C in the kept result's grid: the selected cell, else the selected
    /// row. ⌘⇧C (`whole_row`): the row of the selection.
    pub(crate) fn copy_cell(&mut self, whole_row: bool, cx: &mut Context<Self>) {
        let View::Single(view) = &self.view else { return };
        let Some(table) = &view.table else { return };
        let state = table.read(cx);
        let grid = state.delegate();
        let text = match state.selected_cell() {
            Some((row, _)) if whole_row => grid.row_tsv(row),
            Some((row, col)) => match grid.data_col(col) {
                Some(c) => grid.value(row, c).unwrap_or_default().to_string(),
                None => grid.row_tsv(row),
            },
            None => match state.selected_row() {
                Some(row) => grid.row_tsv(row),
                None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn note_copied(&mut self, what: &'static str, cx: &mut Context<Self>) {
        self.copied = Some(what);
        self.copied_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Export…: the shown result to a file.
    pub(crate) fn export(&mut self, format: jnana_query::ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let View::Single(view) = &self.view else { return };
        let Some(table) = &view.table else { return };
        if self.exporting {
            return;
        }
        let rows = table.read(cx).delegate().export_rows();
        let directory = std::env::var_os("HOME").map(std::path::PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let name = format!("{}.{}", file_stem(&text::first_words(self.sql())), format.extension());
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        self.exporting = true;
        cx.spawn_in(window, async move |this, cx| {
            let target = match path.await {
                Ok(Ok(Some(path))) => Some(path),
                // No save dialog on this system: next to the user's downloads.
                Ok(Err(_)) => Some(directory.join("Downloads").join(&name)),
                _ => None,
            };
            let outcome = match target {
                Some(path) => {
                    let count = rows.len() as u64;
                    let written = cx.background_spawn(async move { std::fs::write(&path, format.render(&rows)).map(|()| path) }).await;
                    Some(match written {
                        Ok(path) => gpui_kit::component::notification::Notification::success(format!(
                            "Exported {} to {}",
                            text::rows_label(count),
                            path.display()
                        )),
                        Err(e) => gpui_kit::component::notification::Notification::error(format!("Couldn’t export: {e}")),
                    })
                }
                None => None,
            };
            _ = this.update_in(cx, |this, window, cx| {
                this.exporting = false;
                if let Some(note) = outcome {
                    use gpui_kit::component::WindowExt as _;
                    window.push_notification(note, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// What a compare computed off the UI thread.
enum Computed {
    Message(Vec<MessageLine>),
    Cell(CellCompare, Vec<TrendPoint>),
    Row(RowCompare),
    Table(Arc<TableDiff>, Arc<ResultSet>, Arc<ResultSet>),
}

fn side_grids(t: &TableCompare, window: &mut Window, cx: &mut App) -> (Entity<TableState<SideGrid>>, Entity<TableState<SideGrid>>) {
    let make = |side: Side, window: &mut Window, cx: &mut App| {
        let grid = SideGrid::new(side, t.diff.clone(), t.a.clone(), t.b.clone(), t.only_changes, window);
        cx.new(|cx| TableState::new(grid, window, cx).row_selectable(true).col_movable(false).sortable(false))
    };
    let (a, b) = (make(Side::A, window, cx), make(Side::B, window, cx));
    // A and B scroll together: their rows line up one for one, so they
    // share one vertical scroll position.
    let handle = a.read(cx).vertical_scroll_handle.clone();
    b.update(cx, |b, _| b.vertical_scroll_handle = handle);
    (a, b)
}

/// A file name from the tab's title.
fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if stem.is_empty() { "history".into() } else { stem.chars().take(40).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_names_are_safe() {
        assert_eq!(file_stem("select count(*) from cu…"), "select_count_from_cu");
        assert_eq!(file_stem("…"), "history");
    }
}
