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
//! The table's leading column is the row numbers; edit mode adds a column of
//! checkboxes after it, which only select ([`ResultsGrid::lead`]).
//!
//! This file owns the grid's data: [`ResultsGrid`] and the small types around
//! it (requests, the empty state, header marks), its constructor and what
//! it asks of the view around it. Behaviour lives in the child modules, one
//! responsibility each (an `impl ResultsGrid` is split across them); a new
//! method goes in the child that owns its responsibility.
//!
//! - rows: the cells and their view order, sort, local filter, find, picked rows
//! - columns: pins, hidden and moved columns, laying the table out, widths
//! - editing: typing into cells, NULL, the rows an agent marked
//! - edits: what edit mode holds: the marks over cells and rows, committed
//!   values, ticks
//! - new_rows: the rows edit mode adds, and the ones that leave the view
//! - carry: the changed rows taken into the grid of a query run again
//! - places: where the changes stand among the rows, and going to one
//! - reorder: a large result's sort and find, off the window's thread
//! - rules: what each column can take, told before anything is sent
//! - open: drawing the cell being typed into, and its keys
//! - whole: the panel's state and what it shows of the chosen cell's value
//! - field: the open cell's field, of one line or of several that keep breaks
//! - saved: what an edit that ran does to the rows, and what is kept of them
//! - tab_edit: Tab, Enter and the arrows from the cell being typed into
//! - header: a table tab's marked header and the column menu
//! - keys: where foreign keys lead from the cells and headers, and the follow raised
//! - delegate: the `TableDelegate` impl, drawing columns, headers, cells, rows
//! - still: a grid as one element while nothing is at it or while it scrolls
//!
//! Not here: the table query bar, paging, and when an edit runs
//! (`crate::table_query`), find's matcher (`crate::find`).

use gpui_kit::base::TestSupportExt as _;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{ActiveTheme as _, Size};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, TextRun, WeakEntity, Window, div,
    font, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use jnana_db::sql::TableQuery;
use jnana_db::{ResultSet, ValueKind};
use jnana_ui::actions::TogglePinColumn;
use jnana_ui::system::EmptyState;
use jnana_ui::{AppIcon, Tone};

/// The 2 px Agent bar down the left of what an agent changed or marked
/// (phase 17 canvas, "Query, table and file tabs": a documented rule, not
/// a spacing).
pub(crate) fn agent_bar(cx: &App) -> gpui_kit::Div {
    div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx))
}

use crate::find::FindMatches;
use crate::formats::ResultRows;
use crate::logic::{compare_cells, display_text, tsv_row};
use crate::pins;

mod carry;
pub(crate) use carry::Held;
mod columns;
mod delegate;
#[cfg(test)]
pub(crate) use delegate::drawn_parts;
mod editing;
pub(crate) use editing::panel_keys;
mod edits;
mod excerpt;
mod field;
use field::Field;
mod header;
mod keys;
pub use keys::{Follow, FollowEvent, FollowHandler, FollowKey};
pub(crate) use keys::{Offer, cell_corner, pointing_at};
mod new_rows;
mod open;
mod places;
pub(crate) use places::{Kinds, Places, Spot};
mod reorder;
pub(crate) use reorder::BACKGROUND_ROWS;
mod rows;
mod rules;
pub(crate) use rules::{ColumnRule, Takes};
mod saved;
mod sight;
mod still;
mod tab_edit;
mod temporal;
mod whole;
pub(crate) use whole::{Handover, ValueShown, WholeView};
#[cfg(test)]
pub(crate) use still::take_painted;
pub(crate) use still::{StillGrid, Wake, barred, can_be_still, clamp_sideways, fixed_width, still_headers, widths as column_widths};
pub(crate) use saved::SavedRowValues;
use saved::SavedRows;
pub(crate) use edits::{CellMark, RowMark, RowState, Sides};
use edits::GridEdits;
use new_rows::NewRows;
use columns::{Metrics, header_name_width, whole_pixels};
use editing::CellEditor;
#[cfg(test)]
use editing::typed_value;
use header::HeaderMenu;
pub(crate) use header::pin_label;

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
/// The key of edit mode's checkbox column, table column 1.
const PICK_KEY: &str = "#pick";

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
    /// Edit mode: a struck row's Undo (a data row).
    UndoDelete { row: usize },
}

/// Why a table tab's result has no rows, for the empty state (a regular
/// tab's result needs none: its filters are the grid's own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmptyNote {
    /// The table query's filters (this many) matched nothing in `table`.
    Filtered { filters: usize, table: String },
    /// The table has no rows.
    EmptyTable(String),
    /// A key was followed to a row of `table` that isn't there
    /// (`condition`: "id = 118"), from a row of `back`. `uncommitted`: from
    /// a tab with changes open, which this one can't see.
    NoRow { table: String, condition: String, back: String, uncommitted: bool },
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

/// How far the fetch of a grid's rows got.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Fetch {
    /// It ended (or the grid was made from rows already here).
    #[default]
    Whole,
    /// Rows are still arriving.
    Arriving,
    /// It was stopped part-way: these are only the rows that had come.
    Stopped,
}

/// Compact rows (board `compact-rows`, B): the kit's own custom row size.
pub(crate) const COMPACT_ROW: Size = Size::Size(px(22.));
/// A result whose first rows are more than this many is compact.
const COMPACT_OVER: usize = 50;

pub struct ResultsGrid {
    /// Whether the rows are compact: decided when the first rows are here,
    /// then kept however many more come. `None` while there are none.
    compact: Option<bool>,
    columns: Vec<jnana_db::Column>,
    fetch: Fetch,
    /// Row-major cells, as in [`ResultSet::cells`]; `None` is SQL NULL.
    cells: Arc<Vec<Option<Box<str>>>>,
    /// The keyboard is to come here from this handle once the grid is drawn:
    /// a key pressed on a focused grid that is in no frame yet reaches
    /// nothing.
    keys_from: Option<gpui_kit::FocusHandle>,
    /// Where the grid stood when it was last drawn: an open cell's field
    /// stays inside it.
    pub(crate) viewport: Rc<std::cell::Cell<Option<gpui_kit::Bounds<Pixels>>>>,
    /// The cell that closed because it went out of sight, while the
    /// selection is still on it.
    left_behind: Option<sight::LeftBehind>,
    /// View row → data row: the rows shown, in the order shown.
    order: Arc<Vec<usize>>,
    /// The local sort (regular tabs, or without a handler).
    sort: Option<(usize, ColumnSort)>,
    /// The sort the server applied (a table tab's table query): shown on
    /// the header, the rows already come in that order.
    server_sort: Option<(usize, bool)>,
    /// A regular tab's local filters (and sort, mirrored in `sort`).
    local: Option<TableQuery>,
    /// The table query these rows came from, which the query line may have
    /// left behind (a table tab's grid only).
    pub(crate) rows_of: Option<TableQuery>,
    /// Rows the local filter hides for a value that could not be shown.
    uncompared: usize,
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
    /// Added to the row numbers' column in edit mode, for a change's clock.
    clock_width: Pixels,
    truncated: bool,
    /// Rows picked with Shift+click and Ctrl/⌘+click, as data rows so a sort
    /// keeps them. Empty when only the table's own cell or row is selected.
    picked: BTreeSet<usize>,
    /// The data row a Shift+click extends from: the last row clicked.
    anchor: Option<usize>,
    /// Bumped whenever the rows or their order change, so text made from
    /// them (the Raw view) knows when to be made again.
    revision: u64,
    /// The changes' places at a revision (see [`Self::places`]).
    places: RefCell<Option<(u64, Rc<Places>)>>,
    find: Option<FindMatches>,
    /// The sort or search of a large result under way (`reorder`); a newer
    /// one drops it.
    work: Option<gpui_kit::Task<()>>,
    /// `order` doesn't yet follow `sort`: a background pass is to make it.
    unsorted: bool,
    /// Rows arrived that the sort, filter or Find haven't taken in.
    behind: bool,
    /// When arriving rows were last sorted or searched.
    reordered_at: Option<std::time::Instant>,
    #[cfg(test)]
    sorts_done: usize,
    edit: Option<GridEdits>,
    editor: Option<CellEditor>,
    /// The panel with the chosen cell's whole value, once asked for.
    whole: Option<Box<whole::Whole>>,
    /// Whether the panel can be docked under this grid.
    paneled: bool,
    /// The cell last seen chosen (view row, table column): arrows start there
    /// again once none is.
    last_place: Option<(usize, usize)>,
    /// Why the rows can't be edited, for a value read in the panel.
    value_note: Option<SharedString>,
    /// What is kept of the rows edits changed in this grid.
    saved: SavedRows,
    /// The rows edit mode added.
    added: NewRows,
    /// What keeps temporal values whole.
    temporal: temporal::Temporal,
    /// The checkbox column of edit mode.
    check_width: Pixels,
    /// The rows ticked before a plain click on a row cleared them, so that
    /// the click on that row's checkbox can put them back.
    unticked: Option<(usize, BTreeSet<usize>)>,
    /// Data rows an agent marked (phase 9c): the agent's tint and bar (17l).
    marked: BTreeSet<usize>,
    /// Why a table tab's result is empty (see [`EmptyNote`]).
    empty_note: Option<EmptyNote>,
    /// Whether an empty body draws the empty state at all (see
    /// [`ResultsGrid::set_empty_state`]). On by default.
    empty_state: bool,
    on_request: Option<RequestHandler>,
    /// A table tab's headers; `None` in a query tab.
    marks: Option<HeaderMarks>,
    /// A table tab's foreign keys and who follows them.
    keys: keys::GridKeys,
    /// The data columns in the order the user moved them to (a table
    /// tab's Move left / right and header drags); `None`: the server's.
    moved: Option<Vec<usize>>,
    /// The data column whose header the pointer is on (its marks show).
    hovered_header: Option<usize>,
    header_menu: Option<HeaderMenu>,
    /// The data column whose column menu (the controls') is open.
    menu_column: Option<usize>,
    /// The selected cell (row, table column), and where its row and its
    /// column's header are drawn, for ⇧F10.
    key_cell: Option<(usize, usize)>,
    key_row: jnana_ui::ItemAnchor,
    key_col: jnana_ui::ItemAnchor,
    /// No filter can be added: a tab opened on kept rows has none to run.
    pub(crate) filterless: bool,
    /// The focus of the last header menu opened here: the grid stays live
    /// while it has the keyboard.
    menu_focus: Rc<RefCell<Option<FocusHandle>>>,
    /// Whether the headers carry their ⌄, menus' buttons and tooltips: false
    /// while nothing is at a query or table tab's grid.
    live: bool,
    /// When the last fetch into this grid completed ([`Self::loaded_at`]).
    loaded_at: Option<chrono::DateTime<chrono::Local>>,
    /// What a block's box was short of for its rows, as its live table last
    /// found (`crate::grid_view`); the block grows the box by it.
    pub(crate) overflow: Rc<std::cell::Cell<Pixels>>,
}

impl ResultsGrid {
    /// The table's selection, as its events say it.
    pub(crate) fn keyboard_on(&mut self, cell: Option<(usize, usize)>) {
        self.key_cell = cell;
    }

    /// Where the selected cell's row and column are, for its menu.
    pub(crate) fn cell_anchors(&self) -> (jnana_ui::ItemAnchor, jnana_ui::ItemAnchor) {
        (self.key_row.clone(), self.key_col.clone())
    }

    pub fn new(rs: ResultSet, window: &mut Window, cx: &App) -> Self {
        let mut grid = Self::from_result(rs);
        let cells = grid.cells.clone();
        grid.note_temporal_rows(&cells);
        grid.size_columns(window, cx);
        grid
    }

    fn from_result(rs: ResultSet) -> Self {
        let rows = rs.row_count();
        Self {
            compact: (rows > 0).then_some(rows > COMPACT_OVER),
            view: (0..rs.columns.len()).collect(),
            columns: rs.columns,
            fetch: Fetch::Whole,
            cells: Arc::new(rs.cells),
            order: Arc::new((0..rows).collect()),
            sort: None,
            server_sort: None,
            local: None,
            rows_of: None,
            uncompared: 0,
            pinned: Vec::new(),
            hidden: BTreeSet::new(),
            pin_key: None,
            widths: Vec::new(),
            row_number_width: px(0.),
            clock_width: px(0.),
            truncated: rs.truncated,
            picked: BTreeSet::new(),
            anchor: None,
            revision: 0,
            places: RefCell::default(),
            find: None,
            work: None,
            unsorted: false,
            behind: false,
            keys_from: None,
            viewport: Rc::default(),
            left_behind: None,
            reordered_at: None,
            #[cfg(test)]
            sorts_done: 0,
            edit: None,
            editor: None,
            whole: None,
            paneled: true,
            last_place: None,
            value_note: None,
            saved: SavedRows::default(),
            added: NewRows::default(),
            temporal: Default::default(),
            check_width: px(0.),
            unticked: None,
            marked: BTreeSet::new(),
            empty_note: None,
            empty_state: true,
            on_request: None,
            marks: None,
            keys: Default::default(),
            moved: None,
            hovered_header: None,
            header_menu: None,
            menu_column: None,
            key_cell: None,
            key_row: Default::default(),
            key_col: Default::default(),
            filterless: false,
            menu_focus: Rc::default(),
            live: true,
            loaded_at: None,
            overflow: Rc::default(),
        }
    }

    /// A grid over rows Activity kept: the cells are shared, not copied.
    pub(crate) fn of_kept(columns: Vec<jnana_db::Column>, cells: Arc<Vec<Option<Box<str>>>>, window: &mut Window, cx: &App) -> Self {
        let rows = cells.len() / columns.len().max(1);
        let mut grid = Self::from_result(ResultSet { columns, cells: Vec::new(), truncated: false });
        grid.cells = cells;
        grid.order = Arc::new((0..rows).collect());
        grid.compact = (rows > 0).then_some(rows > COMPACT_OVER);
        grid.filterless = true;
        let cells = grid.cells.clone();
        grid.note_temporal_rows(&cells);
        grid.size_columns(window, cx);
        grid
    }

    /// Whether the rows here still begin with `cells`: false once a filter,
    /// a sort on the server or an edit has replaced them.
    pub(crate) fn holds(&self, cells: &[Option<Box<str>>]) -> bool {
        // Two stand-ins are never known to be the same value.
        self.cells.len() >= cells.len()
            && self.cells[..cells.len()] == *cells
            && !cells.iter().any(|c| c.as_deref().is_some_and(jnana_db::is_stand_in))
    }

    /// The first `max` rows as the server sent them, their columns and how
    /// many rows there are (a tab's Activity keeps these).
    pub(crate) fn first_rows(&self, max: usize) -> (Vec<jnana_db::Column>, Vec<Option<Box<str>>>, usize) {
        let width = self.columns.len();
        let total = if width == 0 { 0 } else { self.cells.len() / width };
        (self.columns.clone(), self.cells[..max.min(total) * width].to_vec(), total)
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

    /// Whether something is at the grid, so its headers carry their controls
    /// (see [`crate::grid_view`]).
    pub(crate) fn set_live(&mut self, live: bool) {
        self.live = live;
    }

    /// Whether a header's menu is open here.
    pub(crate) fn holds_menu(&self, window: &Window, cx: &App) -> bool {
        self.header_menu.is_some()
            || self.menu_column.is_some()
            || self.menu_focus.borrow().as_ref().is_some_and(|menu| menu.contains_focused(window, cx))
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

    /// Whether an empty body draws the empty state ([`EmptyText`]'s title,
    /// line and icon). On by default, which is what the query tab and the
    /// table tab want: "No rows", and Clear filters where it applies.
    ///
    /// Off for a host that says it itself and needs the grid for its header
    /// alone — the terminal mounts the grid in a box exactly one header
    /// tall and writes its own centred line below it, and the empty state
    /// laid out in that body put its table icon in the middle of the header
    /// band (phase 24). [`Self::empty_text`] still answers, so what the
    /// grid would have said is still readable; only the drawing stops. A
    /// table with rows is unaffected either way.
    pub fn set_empty_state(&mut self, shown: bool) {
        self.empty_state = shown;
    }

    /// Whether an empty body draws the empty state (see
    /// [`Self::set_empty_state`]).
    pub fn empty_state_shown(&self) -> bool {
        self.empty_state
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
            Some(EmptyNote::NoRow { table, condition, back, uncommitted }) => {
                // No cause is claimed: the row may be gone, or not ours to see.
                let mut line = format!("The {back} row points to it. It may be deleted, or hidden from you.");
                if *uncommitted {
                    line.push_str(" Rows not committed can’t be seen from another tab.");
                }
                EmptyText { title: format!("No {table} row with {condition}"), line, clear_filters: false }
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
}

fn mono_kind(kind: ValueKind) -> bool {
    !matches!(kind, ValueKind::Text | ValueKind::Bool | ValueKind::Other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::sql::{Filter, FilterOp};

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

    /// Turning the drawing off says nothing about the words: what the grid
    /// would have said is still readable, so a host that draws its own line
    /// can use them. Whether anything is drawn is a tree question, asked in
    /// `tab::ui_tests::empty_body`.
    #[test]
    fn the_empty_states_words_outlive_its_drawing() {
        let mut g = grid(&[]);
        assert!(g.empty_state_shown(), "on by default, for the query tab and the table tab");
        assert_eq!(g.empty_text().title, "No rows");
        g.set_empty_state(false);
        assert!(!g.empty_state_shown());
        assert_eq!(g.empty_text().title, "No rows", "the words are untouched: {:?}", g.empty_text());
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

    /// A stand-in is no value: it sorts after the others either way up, find
    /// doesn't match its words, and a copied column doesn't hold its mark.
    #[test]
    fn a_stand_in_sorts_last_is_not_found_and_copies_without_its_mark() {
        let stand_in = jnana_db::not_shown("9000 characters of text");
        let mut g = grid(&[[Some("1"), Some(stand_in.as_str())], [Some("2"), Some("zebra")], [Some("3"), Some("apple")]]);
        for direction in [ColumnSort::Ascending, ColumnSort::Descending] {
            g.sort = Some((1, direction));
            g.apply_sort(1, direction);
            assert_eq!(g.value(2, 0), Some("1"), "last");
        }
        g.set_find(Some("characters"));
        assert!(g.find.as_ref().is_some_and(|f| f.is_empty()));
        assert!(!g.column_text(1).contains(jnana_db::STAND_IN) && !g.row_tsv(2).contains(jnana_db::STAND_IN));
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
            style: Default::default(),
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
    fn arriving_rows_are_sorted_in_few_passes() {
        let mut g = grid(&[[Some("1"), Some("a")]]);
        g.cycle_sort(0);
        g.cycle_sort(0);
        let before = g.sorts_done;
        for n in 2..=20 {
            g.arrived(vec![Some(n.to_string().into()), Some("x".into())]);
        }
        // The first chunk at once; the rest wait.
        assert!(g.sorts_done - before < 5, "{} passes for 19 chunks", g.sorts_done - before);
        assert_eq!(g.row_count(), 20, "every row is shown meanwhile");
        g.catch_up();
        assert_eq!(g.value(0, 0), Some("20"));
        assert_eq!(g.value(19, 0), Some("1"));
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
            style: Default::default(),
        }));
        assert_eq!(g.row_count(), 1);
        assert_eq!(limit_note(&g, false).as_deref(), Some("Stopped at the 3-row limit"));
        assert_eq!(limit_note(&g, true), None, "the paging line says it");
    }

    #[test]
    fn untouched_cells_keep_their_value() {
        assert_eq!(typed_value(None, ""), None);
        assert_eq!(typed_value(Some("paid"), "paid"), None);
        assert_eq!(typed_value(Some("paid"), "cancelled").as_deref(), Some("cancelled"));
        assert_eq!(typed_value(None, "x").as_deref(), Some("x"));
        assert_eq!(typed_value(Some("x"), "").as_deref(), Some(""), "clearing a value is an empty string");
    }

    #[test]
    fn edits_reach_the_row_shown_after_a_sort_or_a_hidden_key() {
        let mut g = grid(&[[Some("10"), Some("pending")], [Some("25"), Some("paid")], [Some("7"), Some("paid")]]);
        g.set_edit_mode(Some(vec![0]));
        assert_eq!(g.lead(), 2, "the row numbers and the checkboxes");
        // Sorted by id descending: view row 0 is id 25 (data row 1).
        g.sort = Some((0, ColumnSort::Descending));
        g.apply_sort(0, ColumnSort::Descending);
        assert_eq!(g.value(0, 0), Some("25"));
        // Table column 3 is data column 1 (after the checkboxes).
        g.set_cell_null(0, 3);
        assert_eq!(g.take_typed(), [(1, 1, None)]);
        // The key column hidden: table column 2 is now the note.
        g.hide_column(0);
        assert_eq!(g.data_col(2), Some(1));
        g.set_cell_null(2, 2);
        assert_eq!(g.take_typed(), [(2, 1, None)]);
        // A value the cell already shows is no edit.
        g.set_cell_null(2, 2);
        assert!(g.take_typed().is_empty());
    }
}
