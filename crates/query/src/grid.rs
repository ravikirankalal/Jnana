//! The results grid: a [`TableDelegate`] over one statement's rows.
//!
//! Rows stay in the order the server sent them; sorting reorders a view
//! permutation (`order`), so the original order comes back with
//! [`ColumnSort::Default`] and rows appended by a streaming fetch slot in
//! without copying the data.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::{
    FontWeight, InteractiveElement as _, StatefulInteractiveElement as _,
    App, Context, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, Window, div,
    font, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use jnana_db::{ResultSet, ValueKind};

use crate::export::ExportRows;
use crate::logic::{compare_cells, display_text, tsv_row};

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

pub struct ResultsGrid {
    columns: Vec<jnana_db::Column>,
    /// Row-major cells, as in [`ResultSet::cells`]; `None` is SQL NULL.
    cells: Arc<Vec<Option<Box<str>>>>,
    /// View row → data row.
    order: Arc<Vec<usize>>,
    sort: Option<(usize, ColumnSort)>,
    widths: Vec<Pixels>,
    row_number_width: Pixels,
    truncated: bool,
}

impl ResultsGrid {
    pub fn new(rs: ResultSet, window: &mut Window, cx: &App) -> Self {
        let rows = rs.row_count();
        let mut grid = Self {
            columns: rs.columns,
            cells: Arc::new(rs.cells),
            order: Arc::new((0..rows).collect()),
            sort: None,
            widths: Vec::new(),
            row_number_width: px(0.),
            truncated: rs.truncated,
        };
        grid.size_columns(window, cx);
        grid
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
        table_col.checked_sub(1).filter(|c| *c < self.columns.len())
    }

    /// A view row as tab-separated text.
    pub fn row_tsv(&self, row: usize) -> String {
        tsv_row((0..self.columns.len()).map(|c| self.value(row, c)))
    }

    /// The column names as tab-separated text.
    pub fn header_tsv(&self) -> String {
        tsv_row(self.columns.iter().map(|c| Some(c.name.as_str())))
    }

    /// The rows in the order shown, shared rather than copied, so an export
    /// can be written off the UI thread. A later sort or append copies on write.
    pub fn export_rows(&self) -> ExportRows {
        ExportRows::new(self.columns.clone(), self.cells.clone(), self.order.clone())
    }

    fn apply_sort(&mut self, col: usize, sort: ColumnSort) {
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
                let content = self.content_width(c, rows, WIDTH_MAX_CHARS, &metrics);
                (content + metrics.padding).max(metrics.min_width)
            })
            .collect();
        let digits = self.row_count().max(1).to_string().len().max(2);
        self.row_number_width = metrics.mono * digits as f32 + metrics.padding;
    }

    /// The width the header and the first `rows` values of data column `c` need,
    /// counting at most `max_chars` characters per value.
    fn content_width(&self, c: usize, rows: usize, max_chars: usize, m: &Metrics) -> Pixels {
        let col = &self.columns[c];
        let char_w = if mono_kind(col.kind) { m.mono } else { m.sans };
        let widest = (0..rows)
            .map(|r| match self.value(r, c) {
                None => 4, // NULL
                Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
            })
            .max()
            .unwrap_or(0);
        // Header: bold name over the type in mono, plus the sort icon.
        let header = (m.sans * col.name.chars().count() as f32 * 1.08)
            .max(m.mono * col.type_name.chars().count() as f32)
            + m.sort_icon;
        (char_w * widest as f32).max(header)
    }
}

fn mono_kind(kind: ValueKind) -> bool {
    !matches!(kind, ValueKind::Text | ValueKind::Bool | ValueKind::Other)
}

/// Text measurements for sizing columns, from the theme's fonts.
struct Metrics {
    mono: Pixels,
    sans: Pixels,
    padding: Pixels,
    min_width: Pixels,
    sort_icon: Pixels,
}

impl Metrics {
    fn new(window: &mut Window, cx: &App) -> Self {
        let rem = window.rem_size();
        // Table cells use the small text size (0.875rem).
        let size = rems(0.875).to_pixels(rem);
        let ts = window.text_system();
        let width_of = |family: SharedString, fallback: f32| {
            let id = ts.resolve_font(&font(family));
            ts.ch_width(id, size).unwrap_or(size * fallback)
        };
        let mono = width_of(cx.theme().mono_font_family.clone(), 0.6);
        // Average proportional glyph is narrower than "0"; ch is a safe upper bound.
        let sans = width_of(cx.theme().font_family.clone(), 0.55) * 0.92;
        Self {
            mono,
            sans,
            padding: rems(1.25).to_pixels(rem),
            min_width: rems(4.).to_pixels(rem),
            sort_icon: rems(1.).to_pixels(rem),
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
        Some(self.content_width(c, rows, DISPLAY_CHARS, &metrics))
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
        let group = SharedString::from(format!("th-{c}"));
        let (icon, label) = match sorted {
            Some(ColumnSort::Ascending) => (IconName::SortAscending, format!("{}, sorted ascending", col.name)),
            Some(ColumnSort::Descending) => (IconName::SortDescending, format!("{}, sorted descending", col.name)),
            _ => (IconName::ChevronsUpDown, format!("Sort by {}", col.name)),
        };
        let sort_icon = div()
            .flex_none()
            .text_color(theme.muted_foreground)
            .when(sorted.is_none(), |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(0.6)))
            .child(Icon::new(icon).xsmall());
        let name = h_flex()
            .gap_1()
            .min_w_0()
            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).truncate().child(SharedString::from(col.name.clone())))
            .child(sort_icon);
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
            .child(name)
            .child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(SharedString::from(col.type_name.to_ascii_lowercase())),
            )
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
            .when(mono_kind(kind), |this| this.font_family(theme.mono_font_family.clone()));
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
            columns,
            cells: Arc::new(cells),
            sort: None,
            widths: vec![px(10.), px(10.)],
            row_number_width: px(10.),
            truncated: false,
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
        assert_eq!(g.export_rows().to_csv(), "id,note\r\n1,\r\n2,b\r\n");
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
}
