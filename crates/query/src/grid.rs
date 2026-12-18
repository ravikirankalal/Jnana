//! The results grid: a [`TableDelegate`] over one statement's rows.
//!
//! Rows stay in the order the server sent them; sorting and the local
//! filter of a regular tab reorder and narrow a view permutation (`order`),
//! so the original order comes back with [`ColumnSort::Default`] and rows
//! appended by a streaming fetch slot in without copying the data.
//!
//! Columns work the same way: pinned columns come first and stay at the left
//! edge (the table's fixed columns), the rest follow in the server's order,
//! hidden ones are left out, and `view` maps a display position to a data
//! column. Everything that leaves the grid (copy, export) keeps the server's
//! column order.
//!
//! The table's leading columns are the row numbers and, in edit mode, the
//! checkboxes that mark rows for deletion ([`ResultsGrid::lead`]). In edit
//! mode new rows follow the fetched ones.

use gpui_kit::base::TestSupportExt as _;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, TextRun, WeakEntity, Window, div,
    font, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use jnana_db::sql::{RowChange, TableQuery};
use jnana_db::{ResultSet, ValueKind};
use jnana_ui::actions::TogglePinColumn;
use jnana_ui::{AppIcon, Tone};

/// The 2 px Agent bar down the left of what an agent changed or marked
/// (phase 17 canvas, "Query, table and file tabs": a documented rule, not
/// a spacing).
pub(crate) fn agent_bar(cx: &App) -> gpui_kit::Div {
    div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx))
}

use crate::edit::EditSession;
use crate::find::FindMatches;
use crate::formats::ResultRows;
use crate::logic::{compare_cells, display_text, tsv_row};
use crate::pins;

/// Characters drawn per cell; longer values end with an ellipsis (the full
/// value is still what is copied).
const DISPLAY_CHARS: usize = 300;
/// Rows sampled to size columns when a result arrives.
const WIDTH_SAMPLE_ROWS: usize = 200;
/// Rows measured when a column's resize handle is double-clicked.
const FIT_MAX_ROWS: usize = 20_000;
/// Longest value, in characters, a column grows to fit on arrival.
const WIDTH_MAX_CHARS: usize = 48;

/// The key of the row-number column, which is always table column 0.
const ROW_NUMBER_KEY: &str = "#";
/// The key of edit mode's checkbox column, table column 1 while editing.
const CHECK_KEY: &str = "delete";

/// Header names and monospace values (numbers, dates, ids) are drawn at 12 px
/// on the 15 px base; text values stay at the table's `text_sm`.
const COMPACT_TEXT: f32 = 0.8;

/// What the grid asks of the view around it: changes to the query (the
/// table query in a table tab, the local one in a regular tab).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridRequest {
    /// A header click: ascending, then descending, then none.
    CycleSort(usize),
    /// Sort by a data column (`Some(true)` descending), or stop with `None`.
    Sort(usize, Option<bool>),
    /// "Filter…": a new condition on the data column, in the filter popover.
    Filter(usize),
    /// "Filter by this value" / "Exclude this value".
    FilterValue { column: usize, value: Option<String>, exclude: bool },
    /// "Clear filters" on the empty state: drop every filter.
    ClearFilters,
    /// "Group by {column}" (a data column) or "Stop grouping" (`None`).
    Group(Option<usize>),
    /// A grouped row double-clicked: its rows, filtered to its value.
    OpenGroup { column: usize, value: Option<String> },
    /// A table tab's header ⌄: its column menu, under the mark at `at`.
    OpenColumnMenu { column: usize, at: gpui_kit::Bounds<Pixels> },
}

/// Why a table tab's result has no rows, for the empty state (a regular
/// tab's result needs none: its filters are the grid's own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmptyNote {
    /// The table query's filters (this many) matched nothing in `table`.
    Filtered { filters: usize, table: String },
    /// The table has no rows.
    EmptyTable(String),
}

/// What the empty state says: its title, one line, and whether it offers
/// Clear filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptyText {
    pub title: String,
    pub line: String,
    pub clear_filters: bool,
}

pub type RequestHandler = Rc<dyn Fn(GridRequest, &mut Window, &mut App)>;

/// A table tab's headers (phase 22, Q22-3, DS22 part 2): the header marks
/// at the left edge, the name and type right-aligned, every value
/// right-aligned in the value font. Query tabs keep their headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderMarks {
    /// Each filtered data column's condition, as its mark names it
    /// ("qty >= 2").
    pub filters: Vec<(usize, String)>,
    /// The data column the rows are grouped by.
    pub group: Option<usize>,
}

/// The column menu opened from a header's ⌄: the data column, where ⌄ is.
struct HeaderMenu {
    column: usize,
    at: gpui_kit::Bounds<Pixels>,
    menu: Entity<PopupMenu>,
    _subscription: Subscription,
}

/// A cell being typed into in edit mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditCell {
    /// A fetched cell: data row, data column.
    Fetched(usize, usize),
    /// A new row's cell: new-row index, data column.
    New(usize, usize),
}

struct CellEditor {
    cell: EditCell,
    /// What the cell held when typing started (`None`: NULL or a default).
    initial: Option<String>,
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub struct ResultsGrid {
    columns: Vec<jnana_db::Column>,
    /// Row-major cells, as in [`ResultSet::cells`]; `None` is SQL NULL.
    cells: Arc<Vec<Option<Box<str>>>>,
    /// View row → data row: the rows shown, in the order shown.
    order: Arc<Vec<usize>>,
    /// The local sort (regular tabs, or without a handler).
    sort: Option<(usize, ColumnSort)>,
    /// The sort the server applied (a table tab's table query): shown on
    /// the header, the rows already come in that order.
    server_sort: Option<(usize, bool)>,
    /// A regular tab's local filters (and sort, mirrored in `sort`).
    local: Option<TableQuery>,
    /// Display position (after the leading columns) → data column.
    view: Vec<usize>,
    /// Pinned data columns, in the order they were pinned.
    pinned: Vec<usize>,
    hidden: BTreeSet<usize>,
    /// Where the pins are remembered; `None` keeps them to this grid.
    pin_key: Option<String>,
    /// Indexed by data column.
    widths: Vec<Pixels>,
    row_number_width: Pixels,
    /// Edit mode's checkbox column: 32 px, as the board's.
    check_width: Pixels,
    truncated: bool,
    /// Rows picked with Shift+click and Ctrl/⌘+click, as data rows so a sort
    /// keeps them. Empty when only the table's own cell or row is selected.
    picked: BTreeSet<usize>,
    /// The data row a Shift+click extends from: the last row clicked.
    anchor: Option<usize>,
    /// Bumped whenever the rows or their order change, so text made from
    /// them (the Raw view) knows when to be made again.
    revision: u64,
    find: Option<FindMatches>,
    edit: Option<EditSession>,
    editor: Option<CellEditor>,
    /// Data rows an agent marked (phase 9c): the agent's tint and bar (17l).
    marked: BTreeSet<usize>,
    /// Cells (data row, data column) whose pending value an agent set
    /// (17l): the agent's tint and bar until Review applies or discards
    /// them, or the user types over them.
    agent_cells: BTreeSet<(usize, usize)>,
    /// Why a table tab's result is empty (see [`EmptyNote`]).
    empty_note: Option<EmptyNote>,
    on_request: Option<RequestHandler>,
    /// A table tab's headers; `None` in a query tab.
    marks: Option<HeaderMarks>,
    /// The data columns in the order the user moved them to (a table
    /// tab's Move left / right and header drags); `None`: the server's.
    moved: Option<Vec<usize>>,
    /// The data column whose header the pointer is on (its marks show).
    hovered_header: Option<usize>,
    header_menu: Option<HeaderMenu>,
    /// The data column whose column menu (the controls') is open.
    menu_column: Option<usize>,
    /// When the last fetch into this grid completed ([`Self::loaded_at`]).
    loaded_at: Option<chrono::DateTime<chrono::Local>>,
}

impl ResultsGrid {
    pub fn new(rs: ResultSet, window: &mut Window, cx: &App) -> Self {
        let mut grid = Self::from_result(rs);
        grid.size_columns(window, cx);
        grid
    }

    fn from_result(rs: ResultSet) -> Self {
        let rows = rs.row_count();
        Self {
            view: (0..rs.columns.len()).collect(),
            columns: rs.columns,
            cells: Arc::new(rs.cells),
            order: Arc::new((0..rows).collect()),
            sort: None,
            server_sort: None,
            local: None,
            pinned: Vec::new(),
            hidden: BTreeSet::new(),
            pin_key: None,
            widths: Vec::new(),
            row_number_width: px(0.),
            check_width: px(0.),
            truncated: rs.truncated,
            picked: BTreeSet::new(),
            anchor: None,
            revision: 0,
            find: None,
            edit: None,
            editor: None,
            marked: BTreeSet::new(),
            agent_cells: BTreeSet::new(),
            empty_note: None,
            on_request: None,
            marks: None,
            moved: None,
            hovered_header: None,
            header_menu: None,
            menu_column: None,
            loaded_at: None,
        }
    }

    /// A fetch into this grid completed at `at` (its stream ended, a page
    /// came in, a refresh replaced the rows, the same rows included).
    pub fn mark_loaded(&mut self, at: chrono::DateTime<chrono::Local>) {
        self.loaded_at = Some(at);
    }

    /// When the last fetch into this grid completed; `None` while its
    /// first fetch is still streaming.
    pub fn loaded_at(&self) -> Option<chrono::DateTime<chrono::Local>> {
        self.loaded_at
    }

    /// Test hook: the rows as fetched (for a refresh of the same rows).
    #[cfg(any(test, feature = "test-support"))]
    pub fn cells_for_test(&self) -> Vec<Option<Box<str>>> {
        self.cells.as_ref().clone()
    }

    /// The data column whose column menu is open (its header stays
    /// revealed and its ⌄ shows no tooltip over the menu).
    pub fn set_menu_column(&mut self, column: Option<usize>) {
        self.menu_column = column;
    }

    /// Draws a table tab's headers and cells (see [`HeaderMarks`]); `None`
    /// keeps a query tab's. Call `fit_to_sample` after turning them on.
    pub fn set_header_marks(&mut self, marks: Option<HeaderMarks>) {
        self.marks = marks;
    }

    pub fn header_marks(&self) -> Option<&HeaderMarks> {
        self.marks.as_ref()
    }

    /// Whether every value is right-aligned in the value font (a table
    /// tab), else by its kind.
    fn right_aligned(&self, kind: ValueKind) -> bool {
        self.marks.is_some() || kind.right_aligned()
    }

    fn mono(&self, kind: ValueKind) -> bool {
        self.marks.is_some() || mono_kind(kind)
    }

    /// Where header and menu commands about the query go (sort, filter).
    /// Without one, sorting stays local to the grid.
    pub fn set_request_handler(&mut self, handler: Option<RequestHandler>) {
        self.on_request = handler;
    }

    /// Where header and menu commands go, if anywhere (the automation
    /// driver sends its sort and filter there, as a header click does).
    pub fn request_handler(&self) -> Option<RequestHandler> {
        self.on_request.clone()
    }

    /// The pinned data columns, in pin order.
    pub fn pinned_columns(&self) -> &[usize] {
        &self.pinned
    }

    /// The hidden data columns.
    pub fn hidden_columns(&self) -> Vec<usize> {
        self.hidden.iter().copied().collect()
    }

    /// Why a table tab's result is empty; `None` for a query's result.
    pub fn set_empty_note(&mut self, note: Option<EmptyNote>) {
        self.empty_note = note;
    }

    /// What the empty state says when no rows show: the filters that hide
    /// them, the empty table, or a query that matched nothing.
    pub fn empty_text(&self) -> EmptyText {
        let hide = |n: usize| if n == 1 { "1 filter hides".to_string() } else { format!("{n} filters hide") };
        let local = self.local.as_ref().map_or(0, |q| q.filters.len());
        let fetched = self.fetched_rows();
        if local > 0 && fetched > 0 {
            let rows = if fetched == 1 { "the only row".to_string() } else { format!("all {fetched} rows") };
            return EmptyText { title: "No rows match these filters".into(), line: format!("{} {rows}.", hide(local)), clear_filters: true };
        }
        match &self.empty_note {
            Some(EmptyNote::Filtered { filters, table }) => EmptyText {
                title: "No rows match these filters".into(),
                line: format!("{} every row of {table}.", hide(*filters)),
                clear_filters: true,
            },
            Some(EmptyNote::EmptyTable(table)) => {
                EmptyText { title: format!("{table} is empty"), line: "The table has no rows yet.".into(), clear_filters: false }
            }
            None => EmptyText {
                title: "No rows".into(),
                line: if self.columns.is_empty() {
                    "The query ran and matched nothing.".into()
                } else {
                    "The query ran and matched nothing. The columns it would return are above.".into()
                },
                clear_filters: false,
            },
        }
    }

    /// A regular tab's local filters and sort, when they narrow or order
    /// the rows.
    pub fn local_query(&self) -> Option<&TableQuery> {
        self.local.as_ref()
    }

    fn request(&self, request: GridRequest, window: &mut Window, cx: &mut App) -> bool {
        match &self.on_request {
            Some(handler) => {
                let handler = handler.clone();
                handler(request, window, cx);
                true
            }
            None => false,
        }
    }

    /// Pins the columns remembered under `key` (see [`pins::pin_key`]) and
    /// remembers later changes there. Call before the table is built.
    pub(crate) fn restore_pins(&mut self, key: String, cx: &mut App) {
        let names: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
        let pinned = pins::resolve(&pins::remembered(&key, cx), &names);
        self.set_pinned(pinned);
        self.pin_key = Some(key);
    }

    /// Phase 15g: the result's connection was merged into `to`; later pin
    /// changes are remembered under the kept connection.
    pub(crate) fn move_pin_connection(&mut self, from: uuid::Uuid, to: uuid::Uuid) {
        if let Some(key) = self.pin_key.as_deref().and_then(|k| pins::moved_key(k, from, to)) {
            self.pin_key = Some(key);
        }
    }

    pub fn is_pinned(&self, c: usize) -> bool {
        self.pinned.contains(&c)
    }

    pub fn has_pins(&self) -> bool {
        !self.pinned.is_empty()
    }

    /// Pins data column `c` after the pinned ones, or unpins it, which puts
    /// it back where the server sent it.
    pub fn toggle_pin(&mut self, c: usize) {
        if c >= self.columns.len() {
            return;
        }
        let mut pinned = self.pinned.clone();
        match pinned.iter().position(|p| *p == c) {
            Some(i) => {
                pinned.remove(i);
            }
            None => pinned.push(c),
        }
        self.set_pinned(pinned);
    }

    pub fn unpin_all(&mut self) {
        self.set_pinned(Vec::new());
    }

    /// Sets the pinned data columns (repeats and unknown columns dropped) and
    /// the display order that follows from them.
    fn set_pinned(&mut self, pinned: Vec<usize>) {
        let count = self.columns.len();
        let mut kept = Vec::with_capacity(pinned.len());
        for c in pinned {
            if c < count && !kept.contains(&c) {
                kept.push(c);
            }
        }
        self.pinned = kept;
        self.update_view();
    }

    fn update_view(&mut self) {
        let hidden = &self.hidden;
        // Pinned first (in pin order), then the rest in the order the user
        // moved them to (the server's until then).
        let mut view: Vec<usize> = self.pinned.clone();
        match &self.moved {
            Some(order) => view.extend(order.iter().copied().filter(|c| !self.pinned.contains(c))),
            None => view = pins::display_order(self.columns.len(), &self.pinned),
        }
        self.view = view.into_iter().filter(|c| !hidden.contains(c)).collect();
        self.refresh_find();
    }

    /// Hides data column `c` from the grid (copy and export keep it).
    /// The last shown column stays.
    pub fn hide_column(&mut self, c: usize) {
        if c < self.columns.len() && self.view.len() > 1 {
            self.hidden.insert(c);
            self.update_view();
        }
    }

    /// The order the user moved the columns to; `None` is the server's.
    pub fn moved_columns(&self) -> Option<&[usize]> {
        self.moved.as_deref()
    }

    /// Sets the moved order (unknown and repeated columns dropped, missing
    /// ones after); `None` goes back to the server's.
    pub fn set_moved_columns(&mut self, order: Option<Vec<usize>>) {
        self.moved = order.map(|order| {
            let n = self.columns.len();
            let mut kept: Vec<usize> = Vec::with_capacity(n);
            for c in order {
                if c < n && !kept.contains(&c) {
                    kept.push(c);
                }
            }
            let missing: Vec<usize> = (0..n).filter(|c| !kept.contains(c)).collect();
            kept.extend(missing);
            kept
        });
        if self.moved.as_ref().is_some_and(|m| m.iter().copied().eq(0..self.columns.len())) {
            self.moved = None;
        }
        self.update_view();
    }

    /// The shown column next to data column `c` on the left (`delta` -1) or
    /// right (+1), within its region (pinned or not): where Move left /
    /// right takes it. `None` at the region's edge.
    pub fn move_target(&self, c: usize, delta: isize) -> Option<usize> {
        let pos = self.view.iter().position(|x| *x == c)?;
        let to = pos.checked_add_signed(delta)?;
        let other = *self.view.get(to)?;
        (self.is_pinned(other) == self.is_pinned(c)).then_some(other)
    }

    /// Move left / right: data column `c` swaps places with its shown
    /// neighbour (pinned columns change their pin order).
    pub fn move_by(&mut self, c: usize, delta: isize) {
        let Some(other) = self.move_target(c, delta) else { return };
        if self.is_pinned(c) {
            let (a, b) = (self.pinned.iter().position(|x| *x == c), self.pinned.iter().position(|x| *x == other));
            if let (Some(a), Some(b)) = (a, b) {
                self.pinned.swap(a, b);
            }
            self.update_view();
            return;
        }
        let mut order = self.moved.clone().unwrap_or_else(|| (0..self.columns.len()).collect());
        let (a, b) = (order.iter().position(|x| *x == c), order.iter().position(|x| *x == other));
        if let (Some(a), Some(b)) = (a, b) {
            order.swap(a, b);
        }
        self.set_moved_columns(Some(order));
    }

    pub fn show_all_columns(&mut self) {
        self.hidden.clear();
        self.update_view();
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }

    /// Applies `edit` to the columns of the grid in `table` (pins, hidden
    /// columns, edit mode), then lays the columns out again, keeping the
    /// widths the user dragged and the selected cell on its column.
    pub fn relayout(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, edit: impl FnOnce(&mut Self)) {
        // Widths the user dragged live only in the table until it is refreshed.
        let grid = table.delegate();
        let lead = grid.lead();
        let widths: Vec<(usize, Pixels)> = (lead..lead + grid.view.len())
            .filter_map(|ix| Some((grid.data_col(ix)?, table.col_width(ix)?)))
            .collect();
        let selected = table.selected_cell().and_then(|(row, col)| Some((row, grid.data_col(col)?)));
        let grid = table.delegate_mut();
        let before = (grid.pinned.clone(), grid.view.clone(), grid.lead());
        edit(grid);
        if (grid.pinned.clone(), grid.view.clone(), grid.lead()) == before {
            cx.notify();
            return;
        }
        for (c, width) in widths {
            grid.widths[c] = width;
        }
        if grid.pinned != before.0 {
            grid.remember_pins(cx);
        }
        table.refresh(cx);
        if let Some((row, c)) = selected
            && let Some(col) = table.delegate().table_col(c)
        {
            table.set_selected_cell(row, col, cx);
        }
        cx.notify();
    }

    /// [`Self::relayout`] for a change of pins.
    pub fn change_pins(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, edit: impl FnOnce(&mut Self)) {
        Self::relayout(table, cx, edit)
    }

    fn remember_pins(&self, cx: &mut App) {
        let Some(key) = &self.pin_key else { return };
        let names: Vec<&str> = self.column_names().collect();
        let pinned = self.pinned.iter().map(|c| self.columns[*c].name.clone()).collect();
        pins::remember(key, &names, pinned, cx);
    }

    /// The rows shown (fetched rows the local filter keeps).
    pub fn row_count(&self) -> usize {
        self.order.len()
    }

    /// Every fetched row, whatever the local filter shows.
    pub fn fetched_rows(&self) -> usize {
        self.cells.len() / self.columns.len().max(1)
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn columns(&self) -> &[jnana_db::Column] {
        &self.columns
    }

    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|c| c.name.as_str())
    }

    /// The data column named `name`.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// Appends rows fetched after the first batch (row-major, one cell per
    /// column). The current sort and filter stay applied. Call `cx.notify()`
    /// on the table afterwards, not `refresh`, so scroll position and
    /// selection stay.
    pub fn append_rows(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool) {
        let n = self.columns.len().max(1);
        let first = self.cells.len() / n;
        Arc::make_mut(&mut self.cells).extend(cells);
        let last = self.cells.len() / n;
        self.truncated = truncated;
        if self.local.as_ref().is_some_and(|q| !q.filters.is_empty()) {
            self.rebuild_order();
            return;
        }
        Arc::make_mut(&mut self.order).extend(first..last);
        self.revision += 1;
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
        self.refresh_find();
    }

    /// Replaces every row (a statement fetched again with a larger row
    /// limit); the sort, filter, pins and widths stay.
    pub fn replace_rows(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool) {
        self.cells = Arc::new(cells);
        self.truncated = truncated;
        self.picked.clear();
        self.rebuild_order();
    }

    pub fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated;
    }

    /// Re-fits column widths to the rows now present (after the first chunk
    /// of a streamed result). Call `refresh` on the table to apply them.
    pub fn fit_to_sample(&mut self, window: &mut Window, cx: &App) {
        self.size_columns(window, cx);
    }

    /// Header click without a handler: ascending, then descending, then the
    /// server's order.
    pub fn cycle_sort(&mut self, c: usize) {
        let next = match self.sort {
            Some((s, ColumnSort::Ascending)) if s == c => ColumnSort::Descending,
            Some((s, ColumnSort::Descending)) if s == c => ColumnSort::Default,
            _ => ColumnSort::Ascending,
        };
        self.sort = (next != ColumnSort::Default).then_some((c, next));
        self.apply_sort(c, next);
        self.refresh_find();
    }

    /// The sort shown on data column `c`: `Some(true)` descending.
    pub fn sort_of(&self, c: usize) -> Option<bool> {
        if let Some((s, desc)) = self.server_sort {
            return (s == c).then_some(desc);
        }
        match self.sort {
            Some((s, ColumnSort::Ascending)) if s == c => Some(false),
            Some((s, ColumnSort::Descending)) if s == c => Some(true),
            _ => None,
        }
    }

    /// Marks the sort the server applied (a table query's ORDER BY).
    pub fn set_server_sort(&mut self, sort: Option<(usize, bool)>) {
        self.server_sort = sort;
    }

    /// Filters and sorts the fetched rows locally (a regular tab's query
    /// bar); `None` shows them all in the server's order.
    pub fn set_local_query(&mut self, query: Option<TableQuery>) {
        self.sort = query.as_ref().and_then(|q| q.sorts.first()).and_then(|(name, desc)| {
            let c = self.column_index(name)?;
            Some((c, if *desc { ColumnSort::Descending } else { ColumnSort::Ascending }))
        });
        self.local = query.filter(|q| q.is_refined());
        self.rebuild_order();
    }

    fn rebuild_order(&mut self) {
        let total = self.fetched_rows();
        let filters: Vec<(usize, &jnana_db::sql::Filter)> = self
            .local
            .iter()
            .flat_map(|q| q.filters.iter())
            .filter_map(|f| Some((self.column_index(&f.column)?, f)))
            .collect();
        let any = self.local.as_ref().is_some_and(|q| q.any);
        let n = self.columns.len();
        let cells = &self.cells;
        let keep = |r: usize| {
            if filters.is_empty() {
                return true;
            }
            let test = |(c, f): &(usize, &jnana_db::sql::Filter)| crate::table_query::local_match(f, cells[r * n + c].as_deref());
            if any { filters.iter().any(test) } else { filters.iter().all(test) }
        };
        let order: Vec<usize> = (0..total).filter(|r| keep(*r)).collect();
        self.order = Arc::new(order);
        self.revision += 1;
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
        self.refresh_find();
    }

    /// The value at a view row and a data column (not counting the leading
    /// columns). New rows have no value here.
    pub fn value(&self, row: usize, col: usize) -> Option<&str> {
        let data_row = *self.order.get(row)?;
        self.cell(data_row, col)
    }

    /// The fetched value at a data row and a data column.
    pub fn cell(&self, data_row: usize, col: usize) -> Option<&str> {
        self.cells.get(data_row * self.columns.len() + col).and_then(|c| c.as_deref())
    }

    /// The data row shown at view row `row`; `None` for a new row.
    pub fn data_row(&self, row: usize) -> Option<usize> {
        self.order.get(row).copied()
    }

    /// The view row a data row is shown at; `None` when the local filter
    /// hides it.
    pub fn view_row(&self, data_row: usize) -> Option<usize> {
        self.order.iter().position(|r| *r == data_row)
    }

    /// The value at a view row and data column as the grid shows it: an
    /// unsaved edit's value over the fetched one.
    pub fn shown_value(&self, row: usize, col: usize) -> Option<String> {
        let data_row = *self.order.get(row)?;
        match self.edit.as_ref().and_then(|s| s.edited(data_row, col)) {
            Some(v) => v.clone(),
            None => self.cell(data_row, col).map(str::to_string),
        }
    }

    /// The leading table columns: the row numbers, and the checkboxes in
    /// edit mode.
    pub fn lead(&self) -> usize {
        if self.edit.is_some() { 2 } else { 1 }
    }

    /// The data column behind a table column, `None` for a leading column.
    pub fn data_col(&self, table_col: usize) -> Option<usize> {
        table_col.checked_sub(self.lead()).and_then(|ix| self.view.get(ix).copied())
    }

    /// The table column showing data column `c` (`None` while it is hidden).
    pub fn table_col(&self, c: usize) -> Option<usize> {
        self.view.iter().position(|v| *v == c).map(|ix| ix + self.lead())
    }

    /// A view row as tab-separated text, in the server's column order.
    pub fn row_tsv(&self, row: usize) -> String {
        tsv_row((0..self.columns.len()).map(|c| self.value(row, c)))
    }

    /// The column names as tab-separated text.
    pub fn header_tsv(&self) -> String {
        tsv_row(self.columns.iter().map(|c| Some(c.name.as_str())))
    }

    /// The rows in the order shown, shared rather than copied, so an export
    /// can be written off the UI thread. A later sort or append copies on write.
    pub fn export_rows(&self) -> ResultRows {
        ResultRows::new(self.columns.clone(), self.cells.clone(), self.order.clone())
    }

    /// Changes whenever the rows or their order do.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// A data column's values in the order shown, one per line (NULL as an
    /// empty line), as "Copy column" puts them on the clipboard.
    pub fn column_text(&self, c: usize) -> String {
        (0..self.row_count()).map(|r| self.value(r, c).unwrap_or_default()).collect::<Vec<_>>().join("\n")
    }

    pub fn column_name(&self, c: usize) -> Option<&str> {
        self.columns.get(c).map(|col| col.name.as_str())
    }

    // -- Find ------------------------------------------------------------------

    /// Finds `query` in the shown cells (case-insensitive); `None` or an
    /// empty query ends find.
    pub fn set_find(&mut self, query: Option<&str>) {
        self.find = query.filter(|q| !q.is_empty()).map(|q| {
            let mut m = FindMatches::new(q);
            if let Some(old) = &self.find
                && old.needle() == m.needle()
            {
                m = old.clone();
            }
            m
        });
        self.refresh_find();
    }

    pub fn find_matches(&self) -> Option<&FindMatches> {
        self.find.as_ref()
    }

    fn refresh_find(&mut self) {
        let Some(mut find) = self.find.take() else { return };
        let mut hits = Vec::new();
        for &r in self.order.iter() {
            for &c in &self.view {
                if find.matches(self.cell(r, c)) {
                    hits.push((r, c));
                }
            }
        }
        find.set_hits(hits);
        self.find = Some(find);
    }

    /// Moves to the next (or previous) match; returns its view row and table
    /// column, to select and scroll to.
    pub fn find_step(&mut self, forward: bool) -> Option<(usize, usize)> {
        let (r, c) = self.find.as_mut()?.step(forward)?;
        self.view_cell(r, c)
    }

    /// The current match's view row and table column.
    pub fn find_current(&self) -> Option<(usize, usize)> {
        let (r, c) = self.find.as_ref()?.current()?;
        self.view_cell(r, c)
    }

    fn view_cell(&self, data_row: usize, c: usize) -> Option<(usize, usize)> {
        Some((self.order.iter().position(|x| *x == data_row)?, self.table_col(c)?))
    }

    // -- Edit mode -------------------------------------------------------------

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    pub fn edit_session(&self) -> Option<&EditSession> {
        self.edit.as_ref()
    }

    pub fn edit_session_mut(&mut self) -> Option<&mut EditSession> {
        self.edit.as_mut()
    }

    /// Starts (with a session) or ends edit mode. Lay the table out again
    /// with [`Self::relayout`]: the checkbox column comes and goes.
    pub fn set_edit_session(&mut self, session: Option<EditSession>) {
        self.edit = session;
        self.editor = None;
        // Applied or discarded: no pending cell is the agent's any more.
        self.agent_cells.clear();
    }

    /// The rows the table draws: the shown rows, then the new ones.
    fn table_rows(&self) -> usize {
        self.order.len() + self.edit.as_ref().map_or(0, |e| e.new_rows())
    }

    /// The pending changes as statements' input, keys read from the fetched rows.
    pub fn edit_changes(&self) -> Vec<RowChange> {
        let Some(session) = &self.edit else { return Vec::new() };
        session.changes(|row| session.key_columns().iter().map(|c| self.cell(row, *c).map(str::to_string)).collect())
    }

    /// Adds a new row and starts typing into its first shown column.
    pub fn add_row(&mut self, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<usize> {
        let ix = self.edit.as_mut()?.add_row();
        let row = self.order.len() + ix;
        let col = self.lead();
        self.begin_edit(row, col, window, cx);
        Some(row)
    }

    /// Starts typing into the cell at a table row and column (a double click).
    pub fn begin_edit(&mut self, row: usize, table_col: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.commit_edit(cx);
        let Some(c) = self.data_col(table_col) else { return };
        let Some(session) = &self.edit else { return };
        let (cell, text) = match self.order.get(row) {
            Some(&r) => {
                if session.is_deleted(r) {
                    return;
                }
                let text = match session.edited(r, c) {
                    Some(v) => v.clone(),
                    None => self.cell(r, c).map(str::to_string),
                };
                (EditCell::Fetched(r, c), text)
            }
            None => {
                let ix = row - self.order.len();
                if ix >= session.new_rows() {
                    return;
                }
                (EditCell::New(ix, c), session.new_value(ix, c).cloned().flatten())
            }
        };
        let initial = text.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.unwrap_or_default()));
        let subscription = cx.subscribe_in(&input, window, |table, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                table.delegate_mut().commit_edit(cx);
                table.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            InputEvent::Blur => {
                table.delegate_mut().commit_edit(cx);
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editor = Some(CellEditor { cell, initial, input, _subscription: subscription });
    }

    /// Keeps what was typed into the cell being edited.
    pub fn commit_edit(&mut self, cx: &App) {
        let Some(editor) = self.editor.take() else { return };
        let text = editor.input.read(cx).value().to_string();
        if let Some(value) = typed_value(editor.initial.as_deref(), &text) {
            self.set_edit_value(editor.cell, Some(value));
        }
    }

    /// Drops what was typed into the cell being edited.
    pub fn cancel_edit(&mut self) {
        self.editor = None;
    }

    fn set_edit_value(&mut self, cell: EditCell, value: Option<String>) {
        let original = match cell {
            EditCell::Fetched(r, c) => self.cell(r, c).map(str::to_string),
            EditCell::New(..) => None,
        };
        let Some(session) = self.edit.as_mut() else { return };
        // Whoever sets it now owns it (the agent's own set re-marks it).
        if let EditCell::Fetched(r, c) = cell {
            self.agent_cells.remove(&(r, c));
        }
        match cell {
            EditCell::Fetched(r, c) => session.set_cell(r, c, value, original.as_deref()),
            EditCell::New(ix, c) => session.set_new_value(ix, c, value, false),
        }
        self.revision += 1;
    }

    /// Marks shown rows (view rows) for the user: an agent's highlight.
    pub fn set_marked(&mut self, rows: &[usize]) {
        self.marked = rows.iter().filter_map(|r| self.order.get(*r).copied()).collect();
        self.revision += 1;
    }

    /// Sets a shown row's cell (data column `c`) as an edit, as typing
    /// into it would; `None` is NULL. Needs edit mode.
    pub fn set_cell_value(&mut self, row: usize, c: usize, value: Option<String>) -> bool {
        if self.edit.is_none() || c >= self.columns.len() {
            return false;
        }
        let Some(&r) = self.order.get(row) else { return false };
        self.set_edit_value(EditCell::Fetched(r, c), value);
        true
    }

    /// [`Self::set_cell_value`] by an agent (17l): the cell carries the
    /// agent's tint until Review, or until the user sets it again.
    pub fn set_agent_cell_value(&mut self, row: usize, c: usize, value: Option<String>) -> bool {
        if !self.set_cell_value(row, c, value) {
            return false;
        }
        if let Some(&r) = self.order.get(row) {
            self.agent_cells.insert((r, c));
        }
        true
    }

    /// Whether the pending value of shown row `row`, data column `c`, is
    /// the agent's (17l).
    pub fn is_agent_cell(&self, row: usize, c: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.agent_cells.contains(&(*r, c)))
    }

    /// Whether shown row `row` is one an agent marked.
    pub fn is_marked(&self, row: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.marked.contains(r))
    }

    /// Sets the cell at a table row and column to NULL (or a new row's
    /// cell back to its default).
    pub fn set_cell_null(&mut self, row: usize, table_col: usize) {
        let Some(c) = self.data_col(table_col) else { return };
        match self.order.get(row) {
            Some(&r) => self.set_edit_value(EditCell::Fetched(r, c), None),
            None => {
                let ix = row - self.order.len();
                if let Some(session) = self.edit.as_mut() {
                    session.set_new_value(ix, c, None, true);
                }
            }
        }
    }

    /// Marks every shown row for deletion, or none.
    fn set_all_deleted(&mut self, deleted: bool) {
        let rows: Vec<usize> = self.order.iter().copied().collect();
        if let Some(session) = self.edit.as_mut() {
            for r in rows {
                session.set_deleted(r, deleted);
            }
        }
    }

    fn all_deleted(&self) -> bool {
        self.edit.as_ref().is_some_and(|s| !self.order.is_empty() && self.order.iter().all(|r| s.is_deleted(*r)))
    }

    // -- Multi-row selection -------------------------------------------------

    /// The view rows picked with Shift or Ctrl/⌘ clicks, in the order shown.
    pub fn picked_rows(&self) -> Vec<usize> {
        if self.picked.is_empty() {
            return Vec::new();
        }
        self.order.iter().enumerate().filter(|(_, r)| self.picked.contains(r)).map(|(ix, _)| ix).collect()
    }

    pub fn has_picked_rows(&self) -> bool {
        !self.picked.is_empty()
    }

    /// Whether view row `row` is one of the picked rows.
    pub fn is_picked(&self, row: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.picked.contains(r))
    }

    pub fn clear_picked(&mut self) {
        self.picked.clear();
    }

    /// A left click on view row `row`: a plain click starts over from it,
    /// Shift extends from the last row clicked, Ctrl/⌘ adds or removes it.
    pub fn click_row(&mut self, row: usize, extend: bool, toggle: bool) {
        let Some(&data_row) = self.order.get(row) else { return };
        if extend {
            let from = self
                .anchor
                .and_then(|a| self.order.iter().position(|r| *r == a))
                .unwrap_or(row);
            let (lo, hi) = if from <= row { (from, row) } else { (row, from) };
            if !toggle {
                self.picked.clear();
            }
            self.picked.extend(self.order[lo..=hi].iter().copied());
            if self.anchor.is_none() {
                self.anchor = Some(data_row);
            }
        } else if toggle {
            // The row clicked before counts as picked when Ctrl/⌘ adds to it.
            if self.picked.is_empty()
                && let Some(anchor) = self.anchor
                && anchor != data_row
            {
                self.picked.insert(anchor);
            }
            if !self.picked.remove(&data_row) {
                self.picked.insert(data_row);
            }
            self.anchor = Some(data_row);
        } else {
            self.picked.clear();
            self.anchor = Some(data_row);
        }
    }

    fn apply_sort(&mut self, col: usize, sort: ColumnSort) {
        self.revision += 1;
        let n = self.columns.len();
        let kind = self.columns[col].kind;
        let cells = &self.cells;
        let at = |row: usize| cells[row * n + col].as_deref();
        let order = Arc::make_mut(&mut self.order);
        match sort {
            ColumnSort::Default => order.sort_unstable(),
            ColumnSort::Ascending => order.sort_by(|a, b| compare_cells(at(*a), at(*b), kind)),
            ColumnSort::Descending => order.sort_by(|a, b| compare_cells(at(*b), at(*a), kind)),
        }
    }

    /// Fits each column to its header and a sample of rows, within limits, and
    /// the row-number column to the largest row number.
    fn size_columns(&mut self, window: &mut Window, cx: &App) {
        let metrics = Metrics::new(window, cx);
        let rows = self.row_count().min(WIDTH_SAMPLE_ROWS);
        self.widths = (0..self.columns.len())
            .map(|c| {
                let name = header_name_width(&self.columns[c].name, window, cx);
                let content = self.content_width(c, rows, WIDTH_MAX_CHARS, name, &metrics);
                (content + metrics.padding).max(metrics.min_width)
            })
            .collect();
        let digits = self.row_count().max(1).to_string().len().max(2);
        self.row_number_width = metrics.mono * digits as f32 + metrics.padding;
        self.check_width = rems(2.1333).to_pixels(window.rem_size());
    }

    /// The width the header and the first `rows` values of data column `c` need,
    /// counting at most `max_chars` characters per value; `name` is the
    /// header name's drawn width.
    fn content_width(&self, c: usize, rows: usize, max_chars: usize, name: Pixels, m: &Metrics) -> Pixels {
        let col = &self.columns[c];
        let char_w = if self.mono(col.kind) { m.mono } else { m.sans };
        // A table tab's header: the marks' 2 × 2 block left of the words,
        // the type always shown.
        if self.marks.is_some() {
            let widest = (0..rows)
                .map(|r| match self.value(r, c) {
                    None => 4,
                    Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
                })
                .max()
                .unwrap_or(0);
            let block = m.header_icons;
            let type_width = m.mono * col.type_name.chars().count() as f32;
            return (char_w * widest as f32).max(name.max(type_width) + block);
        }
        let widest = (0..rows)
            .map(|r| match self.value(r, c) {
                None => 4, // NULL
                Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
            })
            .max()
            .unwrap_or(0);
        // Header: the name with the sort, pin and menu icons, over the type in mono.
        let type_width = if m.show_types { m.mono * col.type_name.chars().count() as f32 } else { Pixels::ZERO };
        let header = (name + m.header_icons).max(type_width);
        (char_w * widest as f32).max(header)
    }

    /// The column menu (header ⌄ and right-click): sort, filter, hide, pin,
    /// copy name. Pin goes through [`Self::change_pins`], as the cell menu's
    /// Pin column does, so the pin is remembered for the result's shape.
    fn column_menu(
        menu: PopupMenu,
        table: WeakEntity<TableState<Self>>,
        c: usize,
        name: String,
        hidden: usize,
        pinned: bool,
        cx: &App,
    ) -> PopupMenu {
        // The grid's keys resolve the shortcuts shown (⌘⇧P for the pin).
        let menu = match table.upgrade() {
            Some(t) => menu.action_context(t.focus_handle(cx)),
            None => menu,
        };
        let request = |request: GridRequest| {
            let table = table.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                let Some(table) = table.upgrade() else { return };
                let handler = table.read(cx).delegate().on_request.clone();
                match handler {
                    Some(handler) => handler(request.clone(), window, cx),
                    // No handler: sort here, and there is no filter to add.
                    None => table.update(cx, |t, cx| {
                        if let GridRequest::Sort(c, desc) = request.clone() {
                            let grid = t.delegate_mut();
                            grid.sort = desc.map(|d| (c, if d { ColumnSort::Descending } else { ColumnSort::Ascending }));
                            grid.apply_sort(c, grid.sort.map_or(ColumnSort::Default, |s| s.1));
                            grid.refresh_find();
                            cx.notify();
                        }
                    }),
                }
            }
        };
        let hide = table.clone();
        let show = table.clone();
        // A table tab groups by a column (Q22-4): the count per value.
        let group = table.upgrade().and_then(|t| t.read(cx).delegate().marks.as_ref().map(|m| m.group));
        let mut menu = menu
            .item(PopupMenuItem::new("Sort ascending").on_click(request(GridRequest::Sort(c, Some(false)))))
            .item(PopupMenuItem::new("Sort descending").on_click(request(GridRequest::Sort(c, Some(true)))))
            .separator()
            .item(PopupMenuItem::new("Filter…").on_click(request(GridRequest::Filter(c))));
        if let Some(group) = group {
            menu = match group {
                Some(g) if g == c => menu.item(PopupMenuItem::new("Stop grouping").on_click(request(GridRequest::Group(None)))),
                _ => menu.item(PopupMenuItem::new(format!("Group by {name}")).on_click(request(GridRequest::Group(Some(c))))),
            };
        }
        let mut menu = menu
            .item(PopupMenuItem::new("Hide column").on_click(move |_, _, cx| {
                _ = hide.update(cx, |t, cx| Self::relayout(t, cx, |grid| grid.hide_column(c)));
            }));
        if hidden > 0 {
            menu = menu.item(PopupMenuItem::new(format!("Show hidden columns ({hidden})")).on_click(move |_, _, cx| {
                _ = show.update(cx, |t, cx| Self::relayout(t, cx, Self::show_all_columns));
            }));
        }
        let pin = table.clone();
        // The action shows TogglePinColumn's shortcut; the click pins this
        // header's column (the action pins the selected cell's).
        menu.item(PopupMenuItem::new(pin_label(pinned)).action(Box::new(TogglePinColumn)).on_click(move |_, _, cx| {
            _ = pin.update(cx, |t, cx| Self::change_pins(t, cx, |grid| grid.toggle_pin(c)));
        }))
            .separator()
            .item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }))
    }
}

impl ResultsGrid {
    /// A table tab's header for data column `c` (DS22 part 2): the marks in
    /// their fixed cells, shown on hover; the name and type right-aligned;
    /// ⌄ opens the column menu under it; right-click opens it where clicked.
    fn render_marked_th(&mut self, c: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let col = &self.columns[c];
        let marks = self.marks.clone().unwrap_or_default();
        let pinned = self.is_pinned(c);
        let sort = match self.sort_of(c) {
            None => jnana_ui::SortMark::Off,
            Some(false) => jnana_ui::SortMark::Asc,
            Some(true) => jnana_ui::SortMark::Desc,
        };
        let condition = marks.filters.iter().find(|(f, _)| *f == c).map(|(_, text)| SharedString::from(text.clone()));
        let grouped = marks.group == Some(c);
        let menu_open = self.menu_column == Some(c) || self.header_menu.as_ref().is_some_and(|m| m.column == c);
        let revealed = self.hovered_header == Some(c) || menu_open;
        let table = cx.entity().downgrade();
        let hidden = self.hidden.len();
        let name = col.name.clone();
        // Types always show in table tabs, whatever the preference (PHASE22 #8).
        let type_name = col.type_name.to_ascii_lowercase();
        // The pad the kit gives every cell: the header draws its own.
        let pad = gpui_kit::component::Size::Small.table_cell_padding();
        let (pin_t, sort_t, filter_t, menu_t, ctx_t) = (table.clone(), table.clone(), table.clone(), table.clone(), table.clone());
        let (menu_name, ctx_name) = (name.clone(), name.clone());
        // Keyed on the column's index, not its name: a result set may
        // repeat a name (`select 1 as a, 2 as a`, or a join of two tables
        // with a column each called `id`), and two headers with one id
        // panic as a duplicate a11y node in a debug build and silently
        // mis-target clicks in a release one — the same defect QA 24 hit in
        // Activity's step rows.
        let header = jnana_ui::ColumnHeader::new(format!("th-{c}-{name}"), name.clone(), type_name)
            .pin(pinned, move |_, cx| {
                _ = pin_t.update(cx, |t, cx| Self::change_pins(t, cx, |grid| grid.toggle_pin(c)));
            })
            .sort(sort, move |window, cx| {
                _ = sort_t.update(cx, |t, cx| {
                    if !t.delegate().request(GridRequest::CycleSort(c), window, cx) {
                        t.delegate_mut().cycle_sort(c);
                    }
                    cx.notify();
                });
            })
            .filter(condition, move |window, cx| {
                _ = filter_t.update(cx, |t, cx| {
                    t.delegate().request(GridRequest::Filter(c), window, cx);
                });
            })
            .menu(move |at, window, cx| {
                let Some(t) = menu_t.upgrade() else { return };
                // A table tab's own column menu (values, stays open); the
                // popup menu only without one.
                if let Some(handler) = t.read(cx).delegate().request_handler() {
                    handler(GridRequest::OpenColumnMenu { column: c, at }, window, cx);
                    return;
                }
                let weak = menu_t.clone();
                let name = menu_name.clone();
                let menu = PopupMenu::build(window, cx, move |menu, _, cx| Self::column_menu(menu, weak.clone(), c, name.clone(), hidden, pinned, cx));
                menu.focus_handle(cx).focus(window, cx);
                t.update(cx, |t, cx| {
                    let subscription = cx.subscribe_in(&menu, window, |t, _, _: &gpui_kit::DismissEvent, _, cx| {
                        t.delegate_mut().header_menu = None;
                        cx.notify();
                    });
                    t.delegate_mut().header_menu = Some(HeaderMenu { column: c, at, menu, _subscription: subscription });
                    cx.notify();
                });
            })
            .grouped(grouped)
            .revealed(revealed)
            .menu_open(menu_open);
        let open_menu = self.header_menu.as_ref().filter(|m| m.column == c).map(|m| {
            gpui_kit::deferred(gpui_kit::anchored().position(m.at.bottom_left()).snap_to_window().child(m.menu.clone())).with_priority(1)
        });
        div()
            .id(("sort-header", c))
            .test_support()
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .mx(-pad.left)
            .on_hover(cx.listener(move |t, hovered: &bool, _, cx| {
                let grid = t.delegate_mut();
                if *hovered {
                    grid.hovered_header = Some(c);
                } else if grid.hovered_header == Some(c) {
                    grid.hovered_header = None;
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, cx| Self::column_menu(menu, ctx_t.clone(), c, ctx_name.clone(), hidden, pinned, cx))
            .child(header)
            .children(open_menu)
            .into_any_element()
    }
}

/// The pin item of the column and cell menus, by the column's state.
pub(crate) fn pin_label(pinned: bool) -> &'static str {
    if pinned { "Unpin column" } else { "Pin column" }
}

/// What typing into a cell changed: `None` when the text is what the cell
/// started with (an untouched NULL or default stays as it was, never `''`).
fn typed_value(initial: Option<&str>, text: &str) -> Option<String> {
    (text != initial.unwrap_or_default()).then(|| text.to_string())
}

fn mono_kind(kind: ValueKind) -> bool {
    !matches!(kind, ValueKind::Text | ValueKind::Bool | ValueKind::Other)
}

/// The width of a header name as `render_th` draws it (semibold, 12 px).
fn header_name_width(name: &str, window: &Window, cx: &App) -> Pixels {
    let mut header_font = font(cx.theme().font_family.clone());
    header_font.weight = FontWeight::SEMIBOLD;
    let run = TextRun { len: name.len(), font: header_font, ..Default::default() };
    window.text_system().layout_line(name, rems(COMPACT_TEXT).to_pixels(window.rem_size()), &[run], None).width
}

/// Text measurements for sizing columns, from the theme's fonts.
struct Metrics {
    mono: Pixels,
    sans: Pixels,
    padding: Pixels,
    min_width: Pixels,
    /// The sort, pin and menu icons after a header name, with their gaps.
    header_icons: Pixels,
    /// Whether headers show the type name under the column name.
    show_types: bool,
}

impl Metrics {
    fn new(window: &mut Window, cx: &App) -> Self {
        let rem = window.rem_size();
        // Text cells use the small text size (0.875rem), monospace ones 12 px.
        let size = rems(0.875).to_pixels(rem);
        let mono_size = rems(COMPACT_TEXT).to_pixels(rem);
        let ts = window.text_system();
        let width_of = |family: SharedString, size: Pixels, fallback: f32| {
            let id = ts.resolve_font(&font(family));
            ts.ch_width(id, size).unwrap_or(size * fallback)
        };
        let mono = width_of(cx.theme().mono_font_family.clone(), mono_size, 0.6);
        // Average proportional glyph is narrower than "0"; ch is a safe upper bound.
        let sans = width_of(cx.theme().font_family.clone(), size, 0.55) * 0.92;
        Self {
            show_types: jnana_ui::AppPrefs::global(cx).is_show_column_types(),
            mono,
            sans,
            padding: rems(1.25).to_pixels(rem),
            min_width: rems(4.).to_pixels(rem),
            header_icons: rems(3.25).to_pixels(rem),
        }
    }
}

impl TableDelegate for ResultsGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.view.len() + self.lead()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.table_rows()
    }

    /// No rows: what happened, in a title and one line (canvas "Empty
    /// results say what happened"); filters offer Clear filters.
    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let text = self.empty_text();
        let theme = cx.theme();
        let icon = if text.clear_filters { Icon::new(AppIcon::Filter) } else { Icon::new(IconName::Inbox) };
        let handler = self.on_request.clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_1p5()
            .px_4()
            .text_sm()
            .child(icon.size_5().text_color(theme.muted_foreground))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(text.title))
            .child(div().max_w(rems(26.)).text_center().text_color(theme.muted_foreground).child(text.line))
            .when(text.clear_filters && handler.is_some(), |d| {
                d.child(div().mt_1().child(Button::new("empty-clear-filters").outline().small().label("Clear filters").on_click(
                    move |_, window, cx| {
                        if let Some(handler) = &handler {
                            handler(GridRequest::ClearFilters, window, cx);
                        }
                    },
                )))
            })
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            return Column::new(ROW_NUMBER_KEY, "#")
                .width(self.row_number_width)
                .text_right()
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false);
        }
        let Some(c) = self.data_col(col_ix) else {
            // Edit mode's checkboxes: 32 px, as the board's column.
            return Column::new(CHECK_KEY, "")
                .width(self.check_width)
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false);
        };
        let col = &self.columns[c];
        // No `.sort(..)`: the table would draw its sort control on every
        // column. The header draws its own (see `render_th`), shown on the
        // sorted column and on hover.
        Column::new(SharedString::from(format!("c{c}")), SharedString::from(col.name.clone()))
            .width(self.widths[c])
            // A table tab's headers drag to move (Q22-4).
            .movable(self.marks.is_some())
            // Pinned columns follow the leading columns, so they are the
            // leading fixed columns the table needs; it draws the edge after them.
            .when(self.is_pinned(c), |c| c.fixed_left())
            .when(self.right_aligned(col.kind), |c| c.text_right())
    }

    /// A header dragged in a table tab (the table moves its own column
    /// layout, widths included; within the pinned or unpinned columns
    /// only): the view and the moved order follow.
    fn move_column(&mut self, col_ix: usize, to_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let lead = self.lead();
        let (Some(from), Some(to)) = (col_ix.checked_sub(lead), to_ix.checked_sub(lead)) else { return };
        if from >= self.view.len() || to >= self.view.len() {
            return;
        }
        let c = self.view[from];
        let mut view = self.view.clone();
        view.remove(from);
        view.insert(to, c);
        if self.is_pinned(c) {
            self.pinned = view.iter().copied().filter(|x| self.pinned.contains(x)).collect();
            self.remember_pins(cx);
        } else {
            // In the full order, right after the shown column now before it.
            let mut order = self.moved.clone().unwrap_or_else(|| (0..self.columns.len()).collect());
            order.retain(|x| *x != c);
            let at = match to.checked_sub(1).map(|p| view[p]).filter(|p| !self.is_pinned(*p)) {
                Some(before) => order.iter().position(|x| *x == before).map_or(0, |i| i + 1),
                None => order.iter().position(|x| view[to..].contains(x)).unwrap_or(0),
            };
            order.insert(at, c);
            self.moved = Some(order);
            if self.moved.as_ref().is_some_and(|m| m.iter().copied().eq(0..self.columns.len())) {
                self.moved = None;
            }
        }
        self.view = view;
        self.refresh_find();
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        let Some(c) = self.data_col(col_ix) else { return };
        self.sort = (sort != ColumnSort::Default).then_some((c, sort));
        self.apply_sort(c, sort);
        self.refresh_find();
    }

    fn fit_column(&mut self, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<Pixels> {
        let c = self.data_col(col_ix)?;
        let metrics = Metrics::new(window, cx);
        let rows = self.row_count().min(FIT_MAX_ROWS);
        let name = header_name_width(&self.columns[c].name, window, cx);
        Some(self.content_width(c, rows, DISPLAY_CHARS, name, &metrics))
    }

    fn render_th(&mut self, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if self.marks.is_some()
            && let Some(c) = self.data_col(col_ix)
        {
            return self.render_marked_th(c, window, cx);
        }
        let theme = cx.theme();
        if col_ix == 0 {
            return div()
                .w_full()
                .text_right()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("#")
                .into_any_element();
        }
        let Some(c) = self.data_col(col_ix) else {
            let all = self.all_deleted();
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    Checkbox::new("delete-all-rows")
                        .accessibility_label("Mark all rows for deletion")
                        .checked(all)
                        .on_click(cx.listener(move |table, checked: &bool, _, cx| {
                            table.delegate_mut().set_all_deleted(*checked);
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let col = &self.columns[c];
        let sorted = self.sort_of(c);
        let pinned = self.is_pinned(c);
        let group = SharedString::from(format!("th-{c}"));
        let mut label = match sorted {
            Some(false) => format!("{}, sorted ascending", col.name),
            Some(true) => format!("{}, sorted descending", col.name),
            None => format!("Sort by {}", col.name),
        };
        if pinned {
            label.push_str(", pinned");
        }
        let type_name = SharedString::from(col.type_name.to_ascii_lowercase());
        let show_types = jnana_ui::AppPrefs::global(cx).is_show_column_types();
        // The type is always in the accessible name; on screen only when the
        // preference asks for it, else in the header's tooltip.
        label.push_str(&format!(", {type_name}"));
        let type_tip = type_name.clone();
        // The sorted column's name and its one arrow take the accent, as on
        // the board; other columns show nothing until the ⌄ on hover.
        let sort_icon = sorted.map(|desc| {
            div()
                .flex_none()
                .text_color(theme.primary)
                .child(Icon::new(if desc { IconName::ArrowDown } else { IconName::ArrowUp }).xsmall())
        });
        // Shown on a pinned column only: click to unpin (Pin column is in the
        // column and cell menus).
        let pin_tip = "Unpin column";
        let pin_button = pinned.then(|| div()
            .id(("pin-column", c))
            .flex_none()
            .role(gpui_kit::Role::Button)
            .aria_label(SharedString::from(format!("{pin_tip} {}", col.name)))
            .text_color(theme.muted_foreground)
            .hover(|s| s.text_color(theme.foreground))
            .tooltip(move |window, cx| Tooltip::new(pin_tip).build(window, cx))
            .on_click(cx.listener(move |table, _, _, cx| {
                cx.stop_propagation();
                Self::change_pins(table, cx, |grid| grid.toggle_pin(c));
            }))
            .child(Icon::new(AppIcon::Pin).xsmall()));
        let table = cx.entity().downgrade();
        let hidden = self.hidden.len();
        let name_text = col.name.clone();
        // The ⌄ menu: shown while the header is hovered.
        let menu_table = table.clone();
        let menu_name = name_text.clone();
        let menu_button = div()
            .flex_none()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            // The header sorts on click; the menu button must not.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new(("column-menu", c))
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronDown)
                    .accessibility_label(SharedString::from(format!("Column menu for {}", col.name)))
                    .dropdown_menu(move |menu, _, cx| {
                        Self::column_menu(menu, menu_table.clone(), c, menu_name.clone(), hidden, pinned, cx)
                    }),
            );
        let name = h_flex()
            .gap_1()
            .min_w_0()
            .flex_1()
            .when(col.kind.right_aligned(), |this| this.justify_end())
            .child(
                div()
                    .text_size(rems(COMPACT_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(sorted.is_some(), |this| this.text_color(theme.primary))
                    .truncate()
                    .child(SharedString::from(col.name.clone())),
            )
            .children(sort_icon)
            .children(pin_button);
        v_flex()
            .id(("sort-header", c))
            .test_support()
            .group(group)
            .role(gpui_kit::Role::Button)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .when(col.kind.right_aligned(), |this| this.items_end())
            .on_click(cx.listener(move |table, _, window, cx| {
                let handled = table.delegate().request(GridRequest::CycleSort(c), window, cx);
                if !handled {
                    table.delegate_mut().cycle_sort(c);
                }
                cx.notify();
            }))
            .when(!show_types, |this| this.tooltip(move |window, cx| Tooltip::new(type_tip.clone()).build(window, cx)))
            .context_menu(move |menu, _, cx| {
                Self::column_menu(menu, table.clone(), c, name_text.clone(), hidden, pinned, cx)
            })
            .child(h_flex().w_full().min_w_0().gap_1().child(name).child(menu_button))
            .map(|this| {
                if show_types {
                    this.child(
                        div()
                            .id(("column-type", c))
                            .test_support()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(type_name),
                    )
                } else {
                    this
                }
            })
            .into_any_element()
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let data_row = self.order.get(row_ix).copied();
        let new_ix = row_ix.checked_sub(self.order.len());
        // The cell's own padding, for layers that fill the whole cell.
        let pad = gpui_kit::component::Size::Small.table_cell_padding();
        if col_ix == 0 {
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_end()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .map(|this| match data_row {
                    Some(_) => this.text_color(theme.muted_foreground).child(SharedString::from((row_ix + 1).to_string())),
                    None => this.text_color(theme.success).child("+"),
                })
                .into_any_element();
        }
        let Some(c) = self.data_col(col_ix) else {
            // Edit mode's checkbox: marks a fetched row for deletion.
            let Some(r) = data_row else { return div().into_any_element() };
            let deleted = self.edit.as_ref().is_some_and(|s| s.is_deleted(r));
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    Checkbox::new(("delete-row", r))
                        .accessibility_label(SharedString::from(format!("Mark row {} for deletion", row_ix + 1)))
                        .checked(deleted)
                        .on_click(cx.listener(move |table, checked: &bool, _, cx| {
                            if let Some(session) = table.delegate_mut().edit.as_mut() {
                                session.set_deleted(r, *checked);
                            }
                            table.delegate_mut().revision += 1;
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let kind = self.columns[c].kind;
        let session = self.edit.as_ref();
        let deleted = data_row.is_some_and(|r| session.is_some_and(|s| s.is_deleted(r)));
        // The cell being typed into.
        if let Some(editor) = &self.editor {
            let here = match editor.cell {
                EditCell::Fetched(r, ec) => Some(r) == data_row && ec == c,
                EditCell::New(ix, ec) => Some(ix) == new_ix && ec == c,
            };
            if here {
                let input = editor.input.clone();
                // A 24 px field with a 1 px accent border over the whole cell;
                // Esc is caught before the field so it never keeps the text.
                return h_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .px(rems(0.1333))
                    .capture_key_down(cx.listener(|table, e: &KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            table.delegate_mut().cancel_edit();
                            table.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }
                    }))
                    .child(
                        Input::new(&input)
                            .xsmall()
                            .w_full()
                            .h(rems(1.6))
                            .border_color(theme.primary)
                            .aria_label(SharedString::from(format!("Edit {}", self.columns[c].name)))
                            .when(self.right_aligned(kind), |i| i.text_right())
                            .font_family(theme.mono_font_family.clone()),
                    )
                    .into_any_element();
            }
        }
        // What the cell shows: an edit, the fetched value, or a new row's default.
        enum Shown<'a> {
            Value(Option<&'a str>),
            Default,
        }
        let mut edited = false;
        let shown = match (data_row, new_ix) {
            (Some(r), _) => match session.and_then(|s| s.edited(r, c)) {
                Some(v) => {
                    edited = true;
                    Shown::Value(v.as_deref())
                }
                None => Shown::Value(self.cell(r, c)),
            },
            (None, Some(ix)) => match session.and_then(|s| s.new_value(ix, c)) {
                Some(v) => Shown::Value(v.as_deref()),
                None => Shown::Default,
            },
            (None, None) => Shown::Value(None),
        };
        let find = self.find.as_ref();
        let hit = data_row.is_some_and(|r| find.is_some_and(|f| f.is_hit(r, c)));
        let current = hit && data_row.is_some_and(|r| find.and_then(|f| f.current()) == Some((r, c)));
        // Edits and find matches tint the whole cell: the content then fills
        // the cell (over its padding) instead of sitting inside it.
        // An agent's pending value (17l): the agent's tint and its 2 px bar.
        let by_agent = edited && data_row.is_some_and(|r| self.agent_cells.contains(&(r, c)));
        let tint = if hit {
            Some(theme.warning.opacity(if current { 0.5 } else { 0.24 }))
        } else if by_agent {
            Some(Tone::Agent.tint(cx))
        } else if edited {
            Some(theme.warning.opacity(0.16))
        } else {
            None
        };
        let agent_bar = by_agent.then(|| agent_bar(cx));
        let cell = h_flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .map(|this| match tint {
                Some(tint) => this.absolute().inset_0().pl(pad.left).pr(pad.right).bg(tint),
                None => this.w_full().h_full(),
            })
            .children(agent_bar)
            .when(self.right_aligned(kind), |this| this.justify_end())
            .when(self.mono(kind), |this| this.font_family(theme.mono_font_family.clone()).text_size(rems(COMPACT_TEXT)))
            .when(deleted, |this| this.line_through().text_color(theme.muted_foreground));
        match shown {
            Shown::Default => cell
                .italic()
                .font_family(theme.font_family.clone())
                .text_color(theme.muted_foreground)
                .child("default")
                .into_any_element(),
            Shown::Value(None) => cell
                .italic()
                .text_color(theme.muted_foreground)
                .child("NULL")
                .into_any_element(),
            Shown::Value(Some(v)) => {
                let text: SharedString = match display_text(v, DISPLAY_CHARS) {
                    Some(short) => short.into(),
                    None => SharedString::from(v.to_string()),
                };
                cell.child(div().truncate().child(text)).into_any_element()
            }
        }
    }

    /// Picked rows take the selection tint, deleted and new rows in edit
    /// mode theirs; a left click reports its modifiers to the grid's own
    /// multi-row selection before the table handles it (in the capture
    /// phase, so no cell can stop it).
    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let theme = cx.theme();
        let picked = self.is_picked(row_ix);
        let data_row = self.order.get(row_ix).copied();
        let tint = match (data_row, &self.edit) {
            (Some(r), Some(s)) if s.is_deleted(r) => Some(theme.danger.opacity(0.13)),
            (None, Some(_)) => Some(theme.success.opacity(0.13)),
            _ if picked => Some(theme.table_active),
            (Some(r), _) if self.marked.contains(&r) => Some(Tone::Agent.tint(cx)),
            // The table's own stripes would also fill the space under the
            // last row; the grid stripes its rows here instead.
            _ if row_ix % 2 == 1 => Some(theme.table_even),
            _ => None,
        };
        // A row the agent marked keeps its 2 px Agent bar (who marked it),
        // also while picked.
        let marked = data_row.is_some_and(|r| self.marked.contains(&r));
        let bar = marked.then(|| agent_bar(cx));
        // A grouped view: double-clicking a group shows its rows (Q22-4).
        let group = self.marks.as_ref().and_then(|m| m.group).zip(data_row);
        div()
            .id(("row", row_ix))
            .when_some(group, |this, (c, r)| {
                this.on_click(cx.listener(move |table, e: &gpui_kit::ClickEvent, window, cx| {
                    if e.click_count() != 2 {
                        return;
                    }
                    let value = table.delegate().cell(r, c).map(str::to_string);
                    table.delegate().request(GridRequest::OpenGroup { column: c, value }, window, cx);
                }))
            })
            // A layer under the cells, not the row's background: the table
            // paints its stripe over a row background after this returns.
            .when_some(tint, |this, tint| this.relative().child(div().absolute().inset_0().bg(tint)))
            .when_some(bar, |this, bar| this.relative().child(bar))
            .capture_any_mouse_down(cx.listener(move |table, e: &MouseDownEvent, _, cx| {
                if e.button != MouseButton::Left || row_ix >= table.delegate().row_count() {
                    return;
                }
                let toggle = e.modifiers.secondary(cx);
                table.delegate_mut().click_row(row_ix, e.modifiers.shift, toggle);
                cx.notify();
            }))
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        if col_ix == 0 {
            return Some(if row_ix < self.order.len() { format!("Row {}", row_ix + 1) } else { "New row".into() }.into());
        }
        match self.data_col(col_ix) {
            None => None,
            Some(c) => Some(match self.value(row_ix, c) {
                None => "NULL".into(),
                Some("") => "Empty".into(),
                Some(v) => display_text(v, DISPLAY_CHARS).unwrap_or_else(|| v.to_string()).into(),
            }),
        }
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.data_col(col_ix)
            .and_then(|c| self.value(row_ix, c))
            .unwrap_or_default()
            .to_string()
    }

    fn visible_rows_changed(&mut self, _: Range<usize>, _: &mut Window, _: &mut Context<TableState<Self>>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::sql::{Filter, FilterOp, TableRef};

    /// table_read's "rows loaded at HH:MM": every completed fetch moves the
    /// time, a refresh that returns the same rows into the same grid too;
    /// a grid still streaming its first fetch has none.
    #[test]
    fn every_completed_fetch_moves_loaded_at() {
        use chrono::TimeZone as _;
        let at = |s: u32| chrono::Local.with_ymd_and_hms(2026, 12, 18, 10, 0, s).single().expect("a local time");
        let mut g = grid(&[[Some("1"), Some("a")]]);
        assert_eq!(g.loaded_at(), None, "its first fetch hasn't completed");
        g.mark_loaded(at(1));
        assert_eq!(g.loaded_at(), Some(at(1)));
        // A refresh returns the very same rows into the same grid.
        let same = g.cells_for_test();
        g.replace_rows(same, false);
        g.mark_loaded(at(7));
        assert_eq!(g.loaded_at(), Some(at(7)), "the same rows, a later fetch: the later time");
        assert_eq!(g.fetched_rows(), 1);
    }

    #[test]
    fn the_pin_item_follows_the_column() {
        assert_eq!(pin_label(false), "Pin column");
        assert_eq!(pin_label(true), "Unpin column");
    }

    fn grid(rows: &[[Option<&str>; 2]]) -> ResultsGrid {
        let columns = vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("note", "text")];
        let cells = rows.iter().flatten().map(|c| c.map(Box::from)).collect::<Vec<_>>();
        let mut g = ResultsGrid::from_result(ResultSet { columns, cells, truncated: false });
        g.widths = vec![px(10.), px(10.)];
        g.row_number_width = px(10.);
        g
    }

    #[test]
    fn sort_and_restore() {
        let mut g = grid(&[[Some("10"), Some("b")], [Some("9"), None], [None, Some("a")]]);
        g.sort = Some((0, ColumnSort::Ascending));
        g.apply_sort(0, ColumnSort::Ascending);
        assert_eq!((0..3).map(|r| g.value(r, 0)).collect::<Vec<_>>(), [Some("9"), Some("10"), None]);
        g.apply_sort(0, ColumnSort::Descending);
        assert_eq!((0..3).map(|r| g.value(r, 0)).collect::<Vec<_>>(), [None, Some("10"), Some("9")]);
        g.apply_sort(0, ColumnSort::Default);
        assert_eq!((0..3).map(|r| g.value(r, 0)).collect::<Vec<_>>(), [Some("10"), Some("9"), None]);
    }

    #[test]
    fn header_clicks_cycle_the_sort() {
        let mut g = grid(&[[Some("2"), None], [Some("10"), None], [Some("1"), None]]);
        fn col(g: &ResultsGrid) -> Vec<Option<&str>> {
            (0..3).map(|r| g.value(r, 0)).collect()
        }
        g.cycle_sort(0);
        assert_eq!(col(&g), [Some("1"), Some("2"), Some("10")]);
        assert_eq!(g.sort_of(0), Some(false));
        g.cycle_sort(0);
        assert_eq!(col(&g), [Some("10"), Some("2"), Some("1")]);
        g.cycle_sort(0);
        assert_eq!(col(&g), [Some("2"), Some("10"), Some("1")]);
        assert!(g.sort.is_none());
        // A server sort is shown, not applied.
        g.set_server_sort(Some((1, true)));
        assert_eq!((g.sort_of(1), g.sort_of(0)), (Some(true), None));
    }

    #[test]
    fn appended_rows_follow_the_sort() {
        let mut g = grid(&[[Some("3"), None], [Some("1"), None]]);
        g.sort = Some((0, ColumnSort::Ascending));
        g.apply_sort(0, ColumnSort::Ascending);
        g.append_rows(vec![Some("2".into()), Some("x".into())], true);
        assert_eq!((0..3).map(|r| g.value(r, 0)).collect::<Vec<_>>(), [Some("1"), Some("2"), Some("3")]);
        assert!(g.truncated());
    }

    #[test]
    fn export_follows_the_sort() {
        let mut g = grid(&[[Some("2"), Some("b")], [Some("1"), None]]);
        g.apply_sort(0, ColumnSort::Ascending);
        assert_eq!(csv(&g), "id,note\r\n1,\r\n2,b\r\n");
    }

    fn csv(g: &ResultsGrid) -> String {
        crate::export::ExportFormat::Csv.render(&g.export_rows())
    }

    #[test]
    fn shift_and_ctrl_clicks_pick_rows_that_survive_a_sort() {
        let mut g = grid(&[[Some("3"), None], [Some("1"), None], [Some("2"), None], [Some("4"), None]]);
        g.click_row(0, false, false);
        assert!(!g.has_picked_rows());
        g.click_row(2, true, false);
        assert_eq!(g.picked_rows(), [0, 1, 2]);
        // Shift again re-extends from the same anchor.
        g.click_row(1, true, false);
        assert_eq!(g.picked_rows(), [0, 1]);
        g.click_row(3, false, true);
        assert_eq!(g.picked_rows(), [0, 1, 3]);
        g.click_row(0, false, true);
        assert_eq!(g.picked_rows(), [1, 3]);
        // Sorting by id keeps the same data rows picked: ids 1 and 4.
        let before = g.revision();
        g.cycle_sort(0);
        assert!(g.revision() > before);
        let picked: Vec<_> = g.picked_rows().into_iter().map(|r| g.value(r, 0)).collect();
        assert_eq!(picked, [Some("1"), Some("4")]);
        let only = g.export_rows().only(&g.picked_rows());
        assert_eq!(only.len(), 2);
        g.click_row(2, false, false);
        assert!(!g.has_picked_rows());
        // Ctrl after a plain click picks both rows.
        g.click_row(1, false, true);
        assert_eq!(g.picked_rows(), [1, 2]);
        g.clear_picked();
        assert!(!g.is_picked(1));
    }

    #[test]
    fn column_text_follows_the_order() {
        let mut g = grid(&[[Some("2"), Some("b")], [Some("1"), None]]);
        g.cycle_sort(0);
        assert_eq!(g.column_text(1), "\nb");
        assert_eq!(g.column_name(1), Some("note"));
    }

    #[test]
    fn copy_row_as_tsv() {
        let g = grid(&[[Some("1"), Some("tab\there")], [Some("2"), None]]);
        assert_eq!(g.header_tsv(), "id\tnote");
        assert_eq!(g.row_tsv(0), "1\t\"tab\there\"");
        assert_eq!(g.row_tsv(1), "2\t");
        assert_eq!(g.data_col(0), None);
        assert_eq!(g.data_col(2), Some(1));
    }

    #[test]
    fn pinned_columns_lead_and_unpinning_restores_the_order() {
        let mut g = grid(&[[Some("1"), Some("a")]]);
        g.toggle_pin(1);
        assert!(g.is_pinned(1) && g.has_pins());
        // Table column 1 now shows `note`, column 2 `id`; the row number stays first.
        assert_eq!((0..3).map(|t| g.data_col(t)).collect::<Vec<_>>(), [None, Some(1), Some(0)]);
        assert_eq!(g.table_col(0), Some(2));
        g.toggle_pin(1);
        assert!(!g.has_pins());
        assert_eq!((0..3).map(|t| g.data_col(t)).collect::<Vec<_>>(), [None, Some(0), Some(1)]);
        g.toggle_pin(0);
        g.toggle_pin(1);
        g.toggle_pin(9); // no such column
        assert_eq!(g.pinned, [0, 1]);
        g.unpin_all();
        assert!(!g.has_pins());
    }

    #[test]
    fn copy_and_export_keep_the_server_order_when_pinned() {
        let mut g = grid(&[[Some("1"), Some("a")], [Some("2"), Some("b")]]);
        g.toggle_pin(1);
        assert_eq!(g.header_tsv(), "id\tnote");
        assert_eq!(g.row_tsv(0), "1\ta");
        assert_eq!(csv(&g), "id,note\r\n1,a\r\n2,b\r\n");
        // Sorting is by data column, wherever it is shown.
        g.cycle_sort(1);
        g.cycle_sort(1);
        assert_eq!(g.value(0, 1), Some("b"));
    }

    #[test]
    fn hidden_columns_leave_the_view_but_not_the_copy() {
        let mut g = grid(&[[Some("1"), Some("a")]]);
        g.hide_column(0);
        assert_eq!(g.hidden_count(), 1);
        assert_eq!((0..2).map(|t| g.data_col(t)).collect::<Vec<_>>(), [None, Some(1)]);
        assert_eq!(g.table_col(0), None);
        // The last shown column stays.
        g.hide_column(1);
        assert_eq!(g.view, [1]);
        assert_eq!(g.row_tsv(0), "1\ta");
        g.show_all_columns();
        assert_eq!(g.view, [0, 1]);
    }

    #[test]
    fn local_filters_and_sort_on_the_fetched_rows() {
        let mut g = grid(&[[Some("3"), Some("Paid")], [Some("1"), Some("refunded")], [Some("2"), Some("paid")], [Some("5"), None]]);
        let q = TableQuery {
            filters: vec![Filter::new("note", "text", FilterOp::Contains, "PAID")],
            any: false,
            sorts: vec![("id".into(), true)],
            limit: None,
            group: None,
        };
        g.set_local_query(Some(q.clone()));
        assert_eq!((0..g.row_count()).map(|r| g.value(r, 0)).collect::<Vec<_>>(), [Some("3"), Some("2")]);
        assert_eq!(g.fetched_rows(), 4);
        assert_eq!(g.sort_of(0), Some(true));
        // Appended rows go through the filter too.
        g.append_rows(vec![Some("9".into()), Some("paid".into())], false);
        assert_eq!(g.value(0, 0), Some("9"));
        let mut q2 = q;
        q2.filters = vec![Filter::new("id", "int4", FilterOp::Gt, "2")];
        g.set_local_query(Some(q2));
        assert_eq!(g.row_count(), 3);
        g.set_local_query(None);
        assert_eq!(g.row_count(), 5);
        assert_eq!(g.value(0, 0), Some("3"), "the server's order again");
    }

    #[test]
    fn find_walks_the_shown_cells() {
        let mut g = grid(&[[Some("1"), Some("refunded")], [Some("2"), Some("paid")], [Some("3"), Some("Refunded")]]);
        g.set_find(Some("refund"));
        let m = g.find_matches().unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(g.find_current(), Some((0, 2)));
        assert_eq!(g.find_step(true), Some((2, 2)));
        // Sorting keeps the current match and follows it.
        g.cycle_sort(0);
        g.cycle_sort(0);
        assert_eq!(g.find_current(), Some((0, 2)));
        g.hide_column(1);
        assert!(g.find_matches().unwrap().is_empty());
        g.set_find(None);
        assert!(g.find_matches().is_none());
    }

    #[test]
    fn the_row_limit_note_counts_fetched_rows_and_yields_to_paging() {
        use crate::table_query::limit_note;
        let mut g = grid(&[[Some("1"), Some("paid")], [Some("2"), Some("refunded")], [Some("3"), Some("paid")]]);
        assert_eq!(limit_note(&g, false), None, "not stopped at the limit");
        g.set_truncated(true);
        // A local filter shows one row; the note counts the three fetched.
        g.set_local_query(Some(TableQuery {
            filters: vec![Filter::new("note", "text", FilterOp::Eq, "refunded")],
            any: false,
            sorts: vec![],
            limit: None,
            group: None,
        }));
        assert_eq!(g.row_count(), 1);
        assert_eq!(limit_note(&g, false).as_deref(), Some("Stopped at the 3-row limit"));
        assert_eq!(limit_note(&g, true), None, "the paging line says it");
    }

    #[test]
    fn untouched_cells_keep_their_value() {
        // A new row's default (and a NULL) left as it was stays out of the INSERT.
        assert_eq!(typed_value(None, ""), None);
        assert_eq!(typed_value(Some("paid"), "paid"), None);
        assert_eq!(typed_value(Some("paid"), "cancelled").as_deref(), Some("cancelled"));
        assert_eq!(typed_value(None, "x").as_deref(), Some("x"));
        assert_eq!(typed_value(Some("x"), "").as_deref(), Some(""), "clearing a value is an empty string");
        let mut g = grid(&[[Some("1"), Some("a")]]);
        g.set_edit_session(Some(EditSession::new(jnana_db::sql::TableRef::new("public", "t"), vec![0])));
        g.edit_session_mut().unwrap().add_row();
        assert_eq!(g.edit_changes(), [RowChange::Insert { values: vec![] }], "every column at its default");
    }

    #[test]
    fn edit_mode_adds_the_checkbox_column_and_collects_changes() {
        let mut g = grid(&[[Some("10"), Some("pending")], [Some("25"), Some("pending")]]);
        g.set_edit_session(Some(EditSession::new(TableRef::new("public", "orders"), vec![0])));
        assert_eq!(g.lead(), 2);
        assert_eq!((0..4).map(|t| g.data_col(t)).collect::<Vec<_>>(), [None, None, Some(0), Some(1)]);
        g.set_edit_value(EditCell::Fetched(0, 1), Some("cancelled".into()));
        g.edit_session_mut().unwrap().set_deleted(1, true);
        let ix = g.edit_session_mut().unwrap().add_row();
        g.set_edit_value(EditCell::New(ix, 1), Some("new".into()));
        assert_eq!(g.table_rows(), 3);
        g.set_cell_null(2, 2);
        assert_eq!(
            g.edit_changes(),
            [
                RowChange::Update { key: vec![Some("10".into())], values: vec![(1, Some("cancelled".into()))] },
                RowChange::Delete { key: vec![Some("25".into())] },
                RowChange::Insert { values: vec![(1, Some("new".into()))] },
            ]
        );
        g.set_all_deleted(true);
        assert!(g.all_deleted());
        g.set_edit_session(None);
        assert_eq!(g.lead(), 1);
    }

    #[test]
    fn an_edited_key_is_found_by_its_fetched_value() {
        let mut g = grid(&[[Some("10"), Some("pending")]]);
        g.set_edit_session(Some(EditSession::new(TableRef::new("public", "orders"), vec![0])));
        g.set_edit_value(EditCell::Fetched(0, 0), Some("11".into()));
        assert_eq!(
            g.edit_changes(),
            [RowChange::Update { key: vec![Some("10".into())], values: vec![(0, Some("11".into()))] }],
            "the WHERE finds the row by the key it had"
        );
    }

    #[test]
    fn edits_reach_the_row_shown_after_a_sort_a_filter_or_a_hidden_key() {
        let mut g = grid(&[[Some("10"), Some("pending")], [Some("25"), Some("paid")], [Some("7"), Some("paid")]]);
        g.set_edit_session(Some(EditSession::new(TableRef::new("public", "orders"), vec![0])));
        // Sorted by id descending: view row 0 is id 25 (data row 1).
        g.sort = Some((0, ColumnSort::Descending));
        g.apply_sort(0, ColumnSort::Descending);
        assert_eq!(g.value(0, 0), Some("25"));
        // Table column 3 is data column 1 (after the checkbox and row number).
        g.set_cell_null(0, 3);
        assert_eq!(g.edit_changes(), [RowChange::Update { key: vec![Some("25".into())], values: vec![(1, None)] }]);
        g.edit_session_mut().unwrap().discard();
        // The key column hidden: table column 2 is now the note, and the key
        // still comes from the hidden id.
        g.hide_column(0);
        assert_eq!(g.data_col(2), Some(1));
        g.set_cell_null(2, 2);
        assert_eq!(g.edit_changes(), [RowChange::Update { key: vec![Some("7".into())], values: vec![(1, None)] }]);
    }
}
