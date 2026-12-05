//! The table compare's grids: the diff inside one grid (B's columns, A's
//! removed ones where they were; added and removed rows tinted, changed
//! cells tinted with "was …"), and the two side-by-side grids whose rows
//! line up, with an empty slot where a run has no such row.

use std::sync::Arc;

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Stateful, Styled as _,
    Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::ResultSet;

use crate::compare::{ColumnState, DiffColumn, RowState, TableDiff};

/// Values measured for a column's width.
const SAMPLE_ROWS: usize = 100;

/// Which side a [`SideGrid`] shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    A,
    B,
}

/// A column's width in rems from its name, tag and values.
fn width_of(col: &DiffColumn, values: impl Iterator<Item = usize>, wide: bool) -> f32 {
    let longest = values.take(SAMPLE_ROWS).max().unwrap_or(0).max(col.name.chars().count()).max(col.tag().chars().count() * 9 / 10);
    let w = (longest as f32 * 0.55 + 1.6).clamp(5.0, 20.0);
    if wide { w + 4.0 } else { w }
}

fn rem_px(window: &Window, rem: f32) -> Pixels {
    rems(rem).to_pixels(window.rem_size())
}

/// The row tint of a state (added green, removed red).
fn row_tint(state: RowState, cx: &App) -> Option<Hsla> {
    let theme = cx.theme();
    match state {
        RowState::Added => Some(theme.success.opacity(0.13)),
        RowState::Removed => Some(theme.danger.opacity(0.13)),
        _ => None,
    }
}

fn state_color(state: RowState, cx: &App) -> Hsla {
    let theme = cx.theme();
    match state {
        RowState::Added => theme.success,
        RowState::Removed => theme.danger,
        RowState::Changed => theme.warning,
        RowState::Same => theme.muted_foreground,
    }
}

/// Numbers sit right, in their cells and headers, as in the result grid.
fn right_aligned(col: &DiffColumn) -> bool {
    jnana_db::ValueKind::from_type_name(&col.type_name).right_aligned()
}

/// A one-line label cell ("Row", "changed", a row number), centred on the
/// row like the values beside it.
fn label_cell(text: impl Into<SharedString>, right: bool) -> Div {
    h_flex().w_full().h_full().items_center().when(right, |c| c.justify_end()).text_xs().child(text.into())
}

/// A one-line header ("Row", "#") on the names' line of the two-line
/// headers beside it, not centred under both lines.
fn label_header(text: &'static str, right: bool, cx: &App) -> gpui_kit::AnyElement {
    v_flex()
        .w_full()
        .when(right, |c| c.items_end())
        .gap(rems(0.0667))
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().child(text))
        // An empty second line, the height of the type line.
        .child(div().child("\u{a0}"))
        .into_any_element()
}

fn header(name: &str, tag: String, color: Option<Hsla>, right: bool, cx: &App) -> gpui_kit::AnyElement {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .when(right, |c| c.items_end())
        .gap(rems(0.0667))
        .child(div().truncate().text_xs().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(SharedString::from(name.to_string())))
        .child(div().truncate().text_xs().text_color(color.unwrap_or(theme.muted_foreground)).child(SharedString::from(tag)))
        .into_any_element()
}

fn value_cell(value: Option<&str>, muted: bool, right: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let cell = h_flex()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .when(right, |c| c.justify_end())
        .font_family(theme.mono_font_family.clone())
        .text_xs();
    match value {
        None => cell.italic().text_color(theme.muted_foreground).child("NULL"),
        Some(v) => cell.when(muted, |c| c.text_color(theme.muted_foreground)).child(div().truncate().child(SharedString::from(v.to_string()))),
    }
}

/// The diff inside one grid.
pub struct DiffGrid {
    diff: Arc<TableDiff>,
    a: Arc<ResultSet>,
    b: Arc<ResultSet>,
    /// Indexes into `diff.rows`: every row, or only changes.
    shown: Vec<usize>,
    widths: Vec<Pixels>,
    tag_width: Pixels,
}

impl DiffGrid {
    pub fn new(diff: Arc<TableDiff>, a: Arc<ResultSet>, b: Arc<ResultSet>, only_changes: bool, window: &mut Window) -> Self {
        let widths = diff
            .columns
            .iter()
            .map(|col| {
                let wide = col.state == ColumnState::Same || matches!(col.state, ColumnState::Retyped { .. });
                let changed = wide && diff.rows.iter().any(|r| matches!(diff.cell(&a, &b, r, col), (_, Some(_))));
                let values = diff.rows.iter().map(|r| diff.cell(&a, &b, r, col).0.map_or(4, |v| v.chars().count()));
                rem_px(window, width_of(col, values, changed))
            })
            .collect();
        let shown = diff.shown(only_changes);
        Self { tag_width: rem_px(window, 5.2), diff, a, b, shown, widths }
    }

    pub fn set_only_changes(&mut self, only: bool) {
        self.shown = self.diff.shown(only);
    }

    /// The rows shown as text, for Copy: see [`diff_tsv`].
    pub fn to_tsv(&self) -> String {
        diff_tsv(&self.diff, &self.a, &self.b, &self.shown)
    }
}

/// The `shown` rows of a diff as text, for Copy: a state column, then B's
/// values (A's for removed rows), tab separated with a header line. A value
/// holding a tab, a line break or a quote is quoted, as the result grid's
/// Copy does, so it stays in its cell. NULL and a value the run does not
/// have (a column or row on one side only) are empty.
pub(crate) fn diff_tsv(diff: &TableDiff, a: &ResultSet, b: &ResultSet, shown: &[usize]) -> String {
    let field = |v: &str| {
        if v.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() }
    };
    let mut out = String::from("Row");
    for c in &diff.columns {
        out.push('\t');
        out.push_str(&field(&c.name));
    }
    for &ix in shown {
        let row = &diff.rows[ix];
        out.push('\n');
        out.push_str(row.state.tag());
        for col in &diff.columns {
            out.push('\t');
            out.push_str(&diff.cell(a, b, row, col).0.map(field).unwrap_or_default());
        }
    }
    out
}

impl TableDelegate for DiffGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.diff.columns.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            return Column::new("row-state", "Row").width(self.tag_width).fixed_left().resizable(false).movable(false).selectable(false);
        }
        let col = &self.diff.columns[col_ix - 1];
        Column::new(SharedString::from(format!("d{}", col_ix - 1)), SharedString::from(col.name.clone()))
            .width(self.widths[col_ix - 1])
            .movable(false)
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if col_ix == 0 {
            return label_header("Row", false, cx);
        }
        let col = &self.diff.columns[col_ix - 1];
        let theme = cx.theme();
        let color = match col.state {
            ColumnState::Same => None,
            ColumnState::Added => Some(theme.success),
            ColumnState::Removed => Some(theme.danger),
            ColumnState::Retyped { .. } => Some(theme.warning),
        };
        header(&col.name, col.tag(), color, right_aligned(col), cx)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let tint = self.shown.get(row_ix).and_then(|&i| row_tint(self.diff.rows[i].state, cx));
        div().id(("diff-row", row_ix)).when_some(tint, |this, tint| this.relative().child(div().absolute().inset_0().bg(tint)))
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(row) = self.shown.get(row_ix).map(|&i| &self.diff.rows[i]) else { return div().into_any_element() };
        if col_ix == 0 {
            return label_cell(row.state.tag(), false)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(state_color(row.state, cx))
                .into_any_element();
        }
        let theme = cx.theme().clone();
        let pad = gpui_kit::component::Size::Small.table_cell_padding();
        let col = &self.diff.columns[col_ix - 1];
        let (value, was) = self.diff.cell(&self.a, &self.b, row, col);
        let removed = row.state == RowState::Removed || col.state == ColumnState::Removed;
        let tint = match (&col.state, &was) {
            (ColumnState::Added, _) => Some(theme.success.opacity(0.13)),
            (ColumnState::Removed, _) => Some(theme.danger.opacity(0.13)),
            (_, Some(_)) => Some(theme.warning.opacity(0.16)),
            _ => None,
        };
        let cell = value_cell(value, removed, right_aligned(col), cx);
        let cell = match &was {
            Some(old) => cell.gap(rems(0.4)).child(
                div()
                    .flex_none()
                    .font_family(theme.font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(format!("was {}", old.unwrap_or("NULL")))),
            ),
            None => cell,
        };
        match tint {
            Some(tint) => cell.absolute().inset_0().pl(pad.left).pr(pad.right).bg(tint).into_any_element(),
            None => cell.w_full().h_full().into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let row = &self.diff.rows[*self.shown.get(row_ix)?];
        if col_ix == 0 {
            return Some(if row.state == RowState::Same { "Unchanged".into() } else { row.state.tag().into() });
        }
        let col = self.diff.columns.get(col_ix - 1)?;
        Some(match self.diff.cell(&self.a, &self.b, row, col) {
            (v, Some(old)) => format!("{}, was {}", v.unwrap_or("NULL"), old.unwrap_or("NULL")).into(),
            (v, None) => v.unwrap_or("NULL").to_string().into(),
        })
    }
}

/// One run's side of the side-by-side compare: its own columns, the rows
/// lined up with the other side's.
pub struct SideGrid {
    side: Side,
    diff: Arc<TableDiff>,
    a: Arc<ResultSet>,
    b: Arc<ResultSet>,
    shown: Vec<usize>,
    /// Indexes into `diff.columns` of this side's columns.
    columns: Vec<usize>,
    widths: Vec<Pixels>,
    number_width: Pixels,
}

impl SideGrid {
    pub fn new(side: Side, diff: Arc<TableDiff>, a: Arc<ResultSet>, b: Arc<ResultSet>, only_changes: bool, window: &mut Window) -> Self {
        let columns: Vec<usize> = (0..diff.columns.len())
            .filter(|&i| match side {
                Side::A => diff.columns[i].a.is_some(),
                Side::B => diff.columns[i].b.is_some(),
            })
            .collect();
        let rs = match side {
            Side::A => a.clone(),
            Side::B => b.clone(),
        };
        let widths = columns
            .iter()
            .map(|&i| {
                let col = &diff.columns[i];
                let c = match side {
                    Side::A => col.a,
                    Side::B => col.b,
                };
                let values = (0..rs.row_count()).map(|r| c.and_then(|c| rs.cell(r, c)).map_or(4, |v| v.chars().count()));
                rem_px(window, width_of(col, values, false) * 0.8)
            })
            .collect();
        let shown = diff.shown(only_changes);
        Self { side, number_width: rem_px(window, 2.6), diff, a, b, shown, columns, widths }
    }

    pub fn set_only_changes(&mut self, only: bool) {
        self.shown = self.diff.shown(only);
    }

    fn row_of(&self, row_ix: usize) -> Option<usize> {
        let row = &self.diff.rows[*self.shown.get(row_ix)?];
        match self.side {
            Side::A => row.a,
            Side::B => row.b,
        }
    }
}

impl TableDelegate for SideGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            return Column::new("n", "#").width(self.number_width).text_right().fixed_left().resizable(false).movable(false).selectable(false);
        }
        let col = &self.diff.columns[self.columns[col_ix - 1]];
        Column::new(SharedString::from(format!("s{}", col_ix - 1)), SharedString::from(col.name.clone()))
            .width(self.widths[col_ix - 1])
            .movable(false)
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if col_ix == 0 {
            return label_header("#", true, cx);
        }
        let col = &self.diff.columns[self.columns[col_ix - 1]];
        let theme = cx.theme();
        let color = match (&col.state, self.side) {
            (ColumnState::Added, Side::B) => Some(theme.success),
            (ColumnState::Removed, Side::A) => Some(theme.danger),
            (ColumnState::Retyped { .. }, _) => Some(theme.warning),
            _ => None,
        };
        let tag = match (&col.state, self.side) {
            (ColumnState::Retyped { old }, Side::A) => old.clone(),
            (ColumnState::Added | ColumnState::Removed, _) => col.tag(),
            _ => col.type_name.clone(),
        };
        header(&col.name, tag, color, right_aligned(col), cx)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let state = self.shown.get(row_ix).map(|&i| self.diff.rows[i].state);
        let present = self.row_of(row_ix).is_some();
        let tint = state.filter(|_| present).and_then(|s| row_tint(s, cx));
        div().id(("side-row", row_ix)).when_some(tint, |this, tint| this.relative().child(div().absolute().inset_0().bg(tint)))
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        // An empty slot: this run has no such row.
        let Some(r) = self.row_of(row_ix) else { return div().into_any_element() };
        if col_ix == 0 {
            return label_cell((r + 1).to_string(), true).text_color(cx.theme().muted_foreground).into_any_element();
        }
        let row = &self.diff.rows[self.shown[row_ix]];
        let col = &self.diff.columns[self.columns[col_ix - 1]];
        let (rs, c) = match self.side {
            Side::A => (&self.a, col.a),
            Side::B => (&self.b, col.b),
        };
        let value = c.and_then(|c| rs.cell(r, c));
        let changed = matches!(self.diff.cell(&self.a, &self.b, row, col), (_, Some(_)));
        let pad = gpui_kit::component::Size::Small.table_cell_padding();
        let cell = value_cell(value, false, right_aligned(col), cx);
        if changed {
            cell.absolute().inset_0().pl(pad.left).pr(pad.right).bg(cx.theme().warning.opacity(0.16)).into_any_element()
        } else {
            cell.w_full().h_full().into_any_element()
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let r = self.row_of(row_ix);
        if col_ix == 0 {
            return Some(r.map_or("No such row".into(), |r| format!("Row {}", r + 1)).into());
        }
        let r = r?;
        let col = &self.diff.columns[*self.columns.get(col_ix - 1)?];
        let (rs, c) = match self.side {
            Side::A => (&self.a, col.a),
            Side::B => (&self.b, col.b),
        };
        Some(c.and_then(|c| rs.cell(r, c)).unwrap_or("NULL").to_string().into())
    }
}

#[cfg(test)]
mod tests {
    use jnana_db::history::{KeyRule, diff_results_by};

    use super::diff_tsv;
    use crate::compare::TableDiff;
    use crate::fixtures::result;

    #[test]
    fn copied_diff_rows_keep_tabs_and_line_breaks_in_their_cells() {
        let a = result(&[("id", "int4"), ("note", "text")], &[&["1", "plain"], &["2", "gone"]]);
        let b = result(&[("id", "int4"), ("note", "text")], &[&["1", "two\tparts\nand \"lines\""], &["3", "new"]]);
        let key = KeyRule::FirstColumn("id".into());
        let diff = diff_results_by(&a, &b, &key);
        let t = TableDiff::new(&a, &b, &diff, &key);
        let text = diff_tsv(&t, &a, &b, &t.shown(false));
        let mut lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines.remove(0), "Row\tid\tnote");
        // The quoted value spans two physical lines but is one cell.
        assert!(text.contains("changed\t1\t\"two\tparts\nand \"\"lines\"\"\""), "{text}");
        assert!(text.contains("removed\t2\tgone"));
        assert!(text.contains("added\t3\tnew"));
        // No rows shown: the header alone.
        assert_eq!(diff_tsv(&t, &a, &b, &[]), "Row\tid\tnote");
    }
}
