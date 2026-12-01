//! The results grid: a [`TableDelegate`] over one statement's rows.
//!
//! Rows stay in the order the server sent them; sorting reorders a view
//! permutation (`order`), so the original order comes back with
//! [`ColumnSort::Default`] and rows appended by a streaming fetch slot in
//! without copying the data.
//!
//! Columns work the same way: pinned columns come first and stay at the left
//! edge (the table's fixed columns), the rest follow in the server's order, and
//! `view` maps a display position to a data column. Everything that leaves
//! the grid (copy, export) keeps the server's column order.

use gpui_kit::base::TestSupportExt as _;
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    FontWeight, InteractiveElement as _, StatefulInteractiveElement as _,
    App, Context, Div, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels, SharedString, Stateful,
    Styled as _, TextRun, Window, div, font, prelude::FluentBuilder as _, px, relative, rems,
};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use jnana_db::{ResultSet, ValueKind};
use jnana_ui::AppIcon;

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

/// Header names and monospace values (numbers, dates, ids) are drawn at 12 px
/// on the 15 px base; text values stay at the table's `text_sm`.
const COMPACT_TEXT: f32 = 0.8;

pub struct ResultsGrid {
    columns: Vec<jnana_db::Column>,
    /// Row-major cells, as in [`ResultSet::cells`]; `None` is SQL NULL.
    cells: Arc<Vec<Option<Box<str>>>>,
    /// View row → data row.
    order: Arc<Vec<usize>>,
    sort: Option<(usize, ColumnSort)>,
    /// Display position (after the row-number column) → data column.
    view: Vec<usize>,
    /// Pinned data columns, in the order they were pinned.
    pinned: Vec<usize>,
    /// Where the pins are remembered; `None` keeps them to this grid.
    pin_key: Option<String>,
    /// Indexed by data column.
    widths: Vec<Pixels>,
    row_number_width: Pixels,
    truncated: bool,
    /// Rows picked with Shift+click and Ctrl/⌘+click, as data rows so a sort
    /// keeps them. Empty when only the table's own cell or row is selected.
    picked: BTreeSet<usize>,
    /// The data row a Shift+click extends from: the last row clicked.
    anchor: Option<usize>,
    /// Bumped whenever the rows or their order change, so text made from
    /// them (the Raw view) knows when to be made again.
    revision: u64,
}

impl ResultsGrid {
    pub fn new(rs: ResultSet, window: &mut Window, cx: &App) -> Self {
        let rows = rs.row_count();
        let mut grid = Self {
            view: (0..rs.columns.len()).collect(),
            columns: rs.columns,
            cells: Arc::new(rs.cells),
            order: Arc::new((0..rows).collect()),
            sort: None,
            pinned: Vec::new(),
            pin_key: None,
            widths: Vec::new(),
            row_number_width: px(0.),
            truncated: rs.truncated,
            picked: BTreeSet::new(),
            anchor: None,
            revision: 0,
        };
        grid.size_columns(window, cx);
        grid
    }

    /// Pins the columns remembered under `key` (see [`pins::pin_key`]) and
    /// remembers later changes there. Call before the table is built.
    pub(crate) fn restore_pins(&mut self, key: String, cx: &mut App) {
        let names: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
        let pinned = pins::resolve(&pins::remembered(&key, cx), &names);
        self.set_pinned(pinned);
        self.pin_key = Some(key);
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
        self.view = pins::display_order(count, &kept);
        self.pinned = kept;
    }

    /// Applies `edit` to the pins of the grid in `table`, then lays the
    /// columns out again, keeping the widths the user dragged and the selected
    /// cell on its column, and remembers the new pins.
    pub fn change_pins(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, edit: impl FnOnce(&mut Self)) {
        // Widths the user dragged live only in the table until it is refreshed.
        let grid = table.delegate();
        let widths: Vec<(usize, Pixels)> =
            (1..=grid.view.len()).filter_map(|ix| Some((grid.data_col(ix)?, table.col_width(ix)?))).collect();
        let selected = table.selected_cell().and_then(|(row, col)| Some((row, grid.data_col(col)?)));
        let grid = table.delegate_mut();
        let before = grid.pinned.clone();
        edit(grid);
        if grid.pinned == before {
            return;
        }
        for (c, width) in widths {
            grid.widths[c] = width;
        }
        grid.remember_pins(cx);
        table.refresh(cx);
        if let Some((row, c)) = selected
            && let Some(col) = table.delegate().table_col(c)
        {
            table.set_selected_cell(row, col, cx);
        }
        cx.notify();
    }

    fn remember_pins(&self, cx: &mut App) {
        let Some(key) = &self.pin_key else { return };
        let names: Vec<&str> = self.column_names().collect();
        let pinned = self.pinned.iter().map(|c| self.columns[*c].name.clone()).collect();
        pins::remember(key, &names, pinned, cx);
    }

    pub fn row_count(&self) -> usize {
        self.order.len()
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|c| c.name.as_str())
    }

    /// Appends rows fetched after the first batch (row-major, one cell per
    /// column). The current sort stays applied. Call `cx.notify()` on the
    /// table afterwards, not `refresh`, so scroll position and selection stay.
    pub fn append_rows(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool) {
        let n = self.columns.len().max(1);
        let first = self.cells.len() / n;
        Arc::make_mut(&mut self.cells).extend(cells);
        let last = self.cells.len() / n;
        Arc::make_mut(&mut self.order).extend(first..last);
        self.truncated = truncated;
        self.revision += 1;
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
    }

    pub fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated;
    }

    /// Re-fits column widths to the rows now present (after the first chunk
    /// of a streamed result). Call `refresh` on the table to apply them.
    pub fn fit_to_sample(&mut self, window: &mut Window, cx: &App) {
        self.size_columns(window, cx);
    }

    /// Header click: ascending, then descending, then the server's order.
    pub fn cycle_sort(&mut self, c: usize) {
        let next = match self.sort {
            Some((s, ColumnSort::Ascending)) if s == c => ColumnSort::Descending,
            Some((s, ColumnSort::Descending)) if s == c => ColumnSort::Default,
            _ => ColumnSort::Ascending,
        };
        self.sort = (next != ColumnSort::Default).then_some((c, next));
        self.apply_sort(c, next);
    }

    /// The value at a view row and a data column (not counting the row-number column).
    pub fn value(&self, row: usize, col: usize) -> Option<&str> {
        let data_row = *self.order.get(row)?;
        self.cells.get(data_row * self.columns.len() + col).and_then(|c| c.as_deref())
    }

    /// The data column behind a table column, `None` for the row-number column.
    pub fn data_col(&self, table_col: usize) -> Option<usize> {
        table_col.checked_sub(1).and_then(|ix| self.view.get(ix).copied())
    }

    /// The table column showing data column `c`.
    pub fn table_col(&self, c: usize) -> Option<usize> {
        self.view.iter().position(|v| *v == c).map(|ix| ix + 1)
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
    }

    /// The width the header and the first `rows` values of data column `c` need,
    /// counting at most `max_chars` characters per value; `name` is the
    /// header name's drawn width.
    fn content_width(&self, c: usize, rows: usize, max_chars: usize, name: Pixels, m: &Metrics) -> Pixels {
        let col = &self.columns[c];
        let char_w = if mono_kind(col.kind) { m.mono } else { m.sans };
        let widest = (0..rows)
            .map(|r| match self.value(r, c) {
                None => 4, // NULL
                Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
            })
            .max()
            .unwrap_or(0);
        // Header: the name with the sort and pin icons, over the type in mono.
        let type_width = if m.show_types { m.mono * col.type_name.chars().count() as f32 } else { Pixels::ZERO };
        let header = (name + m.header_icons).max(type_width);
        (char_w * widest as f32).max(header)
    }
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
    /// The sort and pin icons after a header name, with their gaps.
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
            header_icons: rems(2.).to_pixels(rem),
        }
    }
}

impl TableDelegate for ResultsGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.order.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let Some(c) = self.data_col(col_ix) else {
            return Column::new(ROW_NUMBER_KEY, "#")
                .width(self.row_number_width)
                .text_right()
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
            .movable(false)
            // Pinned columns follow the row numbers, so they are the leading
            // fixed columns the table needs; it draws the edge after them.
            .when(self.is_pinned(c), |c| c.fixed_left())
            .when(col.kind.right_aligned(), |c| c.text_right())
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        let Some(c) = self.data_col(col_ix) else { return };
        self.sort = (sort != ColumnSort::Default).then_some((c, sort));
        self.apply_sort(c, sort);
    }

    fn fit_column(&mut self, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<Pixels> {
        let c = self.data_col(col_ix)?;
        let metrics = Metrics::new(window, cx);
        let rows = self.row_count().min(FIT_MAX_ROWS);
        let name = header_name_width(&self.columns[c].name, window, cx);
        Some(self.content_width(c, rows, DISPLAY_CHARS, name, &metrics))
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(c) = self.data_col(col_ix) else {
            return div()
                .w_full()
                .text_right()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("#")
                .into_any_element();
        };
        let col = &self.columns[c];
        let sorted = match self.sort {
            Some((s, sort)) if s == c => Some(sort),
            _ => None,
        };
        let pinned = self.is_pinned(c);
        let group = SharedString::from(format!("th-{c}"));
        let (icon, mut label) = match sorted {
            Some(ColumnSort::Ascending) => (IconName::SortAscending, format!("{}, sorted ascending", col.name)),
            Some(ColumnSort::Descending) => (IconName::SortDescending, format!("{}, sorted descending", col.name)),
            _ => (IconName::ChevronsUpDown, format!("Sort by {}", col.name)),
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
        let sort_icon = div()
            .flex_none()
            .text_color(theme.muted_foreground)
            .when(sorted.is_none(), |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(0.6)))
            .child(Icon::new(icon).xsmall());
        // Always shown on a pinned column (click to unpin); on the others a
        // hover shortcut for "Pin column", which the header's menu also has.
        let pin_tip = if pinned { "Unpin column" } else { "Pin column" };
        let pin_button = div()
            .id(("pin-column", c))
            .flex_none()
            .role(gpui_kit::Role::Button)
            .aria_label(SharedString::from(format!("{pin_tip} {}", col.name)))
            .text_color(theme.muted_foreground)
            .hover(|s| s.text_color(theme.foreground))
            .when(!pinned, |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(0.6)))
            .tooltip(move |window, cx| Tooltip::new(pin_tip).build(window, cx))
            .on_click(cx.listener(move |table, _, _, cx| {
                cx.stop_propagation();
                Self::change_pins(table, cx, |grid| grid.toggle_pin(c));
            }))
            .child(Icon::new(AppIcon::Pin).xsmall());
        let name = h_flex()
            .gap_1()
            .min_w_0()
            // A right-aligned header truncates its name instead of spilling left.
            .max_w(relative(1.))
            .child(
                div()
                    .text_size(rems(COMPACT_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(SharedString::from(col.name.clone())),
            )
            .child(sort_icon)
            .child(pin_button);
        let table = cx.entity().downgrade();
        let any_pinned = self.has_pins();
        v_flex()
            .id(("sort-header", c))
            .group(group)
            .role(gpui_kit::Role::Button)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .when(col.kind.right_aligned(), |this| this.items_end())
            .on_click(cx.listener(move |table, _, _, cx| {
                table.delegate_mut().cycle_sort(c);
                cx.notify();
            }))
            .when(!show_types, |this| this.tooltip(move |window, cx| Tooltip::new(type_tip.clone()).build(window, cx)))
            .context_menu(move |menu, _, _| {
                let toggle = table.clone();
                let all = table.clone();
                menu.item(PopupMenuItem::new(pin_tip).on_click(move |_, _, cx| {
                    _ = toggle.update(cx, |table, cx| Self::change_pins(table, cx, |grid| grid.toggle_pin(c)));
                }))
                .separator()
                .item(PopupMenuItem::new("Unpin all columns").disabled(!any_pinned).on_click(move |_, _, cx| {
                    _ = all.update(cx, |table, cx| Self::change_pins(table, cx, Self::unpin_all));
                }))
            })
            .child(name)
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
        let theme = cx.theme();
        let Some(c) = self.data_col(col_ix) else {
            return div()
                .w_full()
                .text_right()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(SharedString::from((row_ix + 1).to_string()))
                .into_any_element();
        };
        let kind = self.columns[c].kind;
        let cell = h_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .when(kind.right_aligned(), |this| this.justify_end())
            .when(mono_kind(kind), |this| this.font_family(theme.mono_font_family.clone()).text_size(rems(COMPACT_TEXT)));
        match self.value(row_ix, c) {
            None => cell
                .italic()
                .text_color(theme.muted_foreground)
                .child("NULL")
                .into_any_element(),
            Some(v) => {
                let text: SharedString = match display_text(v, DISPLAY_CHARS) {
                    Some(short) => short.into(),
                    None => SharedString::from(v.to_string()),
                };
                cell.child(div().truncate().child(text)).into_any_element()
            }
        }
    }

    /// Picked rows take the selection tint; a left click reports its
    /// modifiers to the grid's own multi-row selection before the table
    /// handles it (in the capture phase, so no cell can stop it).
    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let picked = self.is_picked(row_ix);
        div()
            .id(("row", row_ix))
            // A layer under the cells, not the row's background: the table
            // paints its stripe over a row background after this returns.
            .when(picked, |this| {
                this.relative().child(div().absolute().inset_0().bg(cx.theme().table_active))
            })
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
        match self.data_col(col_ix) {
            None => Some(format!("Row {}", row_ix + 1).into()),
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

    fn grid(rows: &[[Option<&str>; 2]]) -> ResultsGrid {
        let columns = vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("note", "text")];
        let cells = rows.iter().flatten().map(|c| c.map(Box::from)).collect::<Vec<_>>();
        ResultsGrid {
            order: Arc::new((0..rows.len()).collect()),
            view: (0..columns.len()).collect(),
            columns,
            cells: Arc::new(cells),
            sort: None,
            pinned: Vec::new(),
            pin_key: None,
            widths: vec![px(10.), px(10.)],
            row_number_width: px(10.),
            truncated: false,
            picked: BTreeSet::new(),
            anchor: None,
            revision: 0,
        }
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
        g.cycle_sort(0);
        assert_eq!(col(&g), [Some("10"), Some("2"), Some("1")]);
        g.cycle_sort(0);
        assert_eq!(col(&g), [Some("2"), Some("10"), Some("1")]);
        assert!(g.sort.is_none());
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
}
