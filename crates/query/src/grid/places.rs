//! Where the uncommitted changes stand among the rows on show: each changed
//! row's place, what kind of change it is and which columns it changed, kept
//! sorted until the rows or the marks change, so a scroll asks without a pass
//! over the rows; going from the selected cell to a change; and where the
//! last chosen cell was, for the arrows to start from.
//!
//! A changed row held out of view (not in these results) has no place here.
//!
//! Not here: what is past the edges of the view and the buttons for it
//! (`crate::grid_view`), the marks themselves (`edits`), columns (`columns`).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use gpui_kit::ScrollStrategy;
use jnana_ui::system::{DiffKind, EdgeTrack};

use super::*;

/// Edits, inserts and deletes.
pub(crate) type Kinds = (usize, usize, usize);

/// One changed row on show.
#[derive(Debug)]
pub(crate) struct Spot {
    /// Its view row.
    pub at: usize,
    /// Its data row.
    pub row: usize,
    pub kind: DiffKind,
    /// The data columns changed: none for a delete.
    pub cols: Vec<usize>,
}

pub(crate) struct Places {
    /// In the order shown.
    spots: Vec<Spot>,
    /// The kinds among the first n spots, for n from none to all.
    sums: Vec<Kinds>,
    /// Changed cells by data column.
    columns: BTreeMap<usize, usize>,
    /// The ticks down the whole of the rows.
    pub track: Rc<EdgeTrack>,
}

impl Places {
    fn new(spots: Vec<Spot>, rows: usize) -> Self {
        let mut sum = (0, 0, 0);
        let mut sums = Vec::with_capacity(spots.len() + 1);
        sums.push(sum);
        let mut columns = BTreeMap::new();
        for spot in &spots {
            match spot.kind {
                DiffKind::Edit => sum.0 += 1,
                DiffKind::Insert => sum.1 += 1,
                DiffKind::Delete => sum.2 += 1,
            }
            sums.push(sum);
            for &col in &spot.cols {
                *columns.entry(col).or_insert(0) += 1;
            }
        }
        let track = Rc::new(EdgeTrack::new(rows, spots.iter().map(|s| (s.at, s.kind))));
        Self { spots, sums, columns, track }
    }

    pub fn is_empty(&self) -> bool {
        self.spots.is_empty()
    }

    /// How many spots are before view row `row`.
    fn index(&self, row: usize) -> usize {
        self.spots.partition_point(|s| s.at < row)
    }

    /// The changed rows before view row `row`, by kind.
    pub fn before(&self, row: usize) -> Kinds {
        self.sums.get(self.index(row)).copied().unwrap_or_default()
    }

    /// The changed rows from view row `row` on, by kind.
    pub fn from(&self, row: usize) -> Kinds {
        let (all, before) = (self.sums.last().copied().unwrap_or_default(), self.before(row));
        (all.0 - before.0, all.1 - before.1, all.2 - before.2)
    }

    /// The changed rows among the view rows `rows`.
    pub fn within(&self, rows: Range<usize>) -> &[Spot] {
        let start = self.index(rows.start);
        let end = self.index(rows.end).max(start);
        self.spots.get(start..end).unwrap_or_default()
    }

    /// The nearest changed row before view row `row`.
    pub fn last_before(&self, row: usize) -> Option<&Spot> {
        self.spots.get(..self.index(row))?.last()
    }

    /// The nearest changed row at or after view row `row`.
    pub fn first_from(&self, row: usize) -> Option<&Spot> {
        self.spots.get(self.index(row))
    }

    /// The changed cells of data column `col`.
    pub fn changes_in(&self, col: usize) -> usize {
        self.columns.get(&col).copied().unwrap_or(0)
    }
}

impl ResultsGrid {
    /// The changes' places, made again only when the rows or marks changed.
    pub(crate) fn places(&self) -> Rc<Places> {
        if let Some((revision, places)) = self.places.borrow().as_ref()
            && *revision == self.revision
        {
            return places.clone();
        }
        let places = Rc::new(self.find_places());
        *self.places.borrow_mut() = Some((self.revision, places.clone()));
        places
    }

    fn find_places(&self) -> Places {
        let mut changed: BTreeMap<usize, (DiffKind, BTreeSet<usize>)> = BTreeMap::new();
        if let Some(edit) = &self.edit {
            for &(row, col) in edit.marks.keys() {
                changed.entry(row).or_insert_with(|| (DiffKind::Edit, BTreeSet::new())).1.insert(col);
            }
            for (&row, mark) in &edit.row_marks {
                if edit.gone.contains(&row) {
                    continue;
                }
                if mark.delete.is_some() {
                    changed.insert(row, (DiffKind::Delete, BTreeSet::new()));
                } else if let Some(new) = self.added.rows.get(&row).filter(|n| !n.committed && !n.dropped) {
                    let entry = changed.entry(row).or_insert_with(|| (DiffKind::Insert, BTreeSet::new()));
                    entry.0 = DiffKind::Insert;
                    entry.1.extend(new.given.iter().copied());
                }
            }
        }
        // Nothing changed: no pass over the rows.
        let mut spots = Vec::with_capacity(changed.len());
        if !changed.is_empty() {
            for (at, &row) in self.order.iter().enumerate() {
                if let Some((kind, cols)) = changed.remove(&row) {
                    spots.push(Spot { at, row, kind, cols: cols.into_iter().collect() });
                }
            }
        }
        Places::new(spots, self.order.len())
    }

    /// The first changed cell in a hidden column: its data row and column.
    pub(crate) fn first_hidden_change(&self) -> Option<(usize, usize)> {
        let places = self.places();
        places.spots.iter().find_map(|s| s.cols.iter().find(|c| self.hidden.contains(c)).map(|&c| (s.row, c)))
    }

    /// The column of a changed row to go to: its first one on show.
    pub(crate) fn first_shown(&self, spot: &Spot) -> Option<usize> {
        spot.cols.iter().filter_map(|&c| Some((self.table_col(c)?, c))).min().map(|(_, c)| c)
    }

    /// Selects the cell at data row `row` and data column `col` (with none,
    /// the column selected now), brings it into view and gives the grid the
    /// keyboard. No scroll is animated.
    pub(crate) fn go_to(table: &mut TableState<Self>, row: usize, col: Option<usize>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let Some(view) = grid.view_row(row) else { return };
        let lead = grid.lead();
        let col = col
            .and_then(|c| grid.table_col(c))
            .or_else(|| table.selected_cell().map(|(_, c)| c).filter(|c| *c >= lead))
            .unwrap_or(lead);
        table.set_selected_cell(view, col, cx);
        // Leaves a row that is wholly in view where it is.
        table.vertical_scroll_handle.scroll_to_item(view, ScrollStrategy::Center);
        Self::show_column(table, col, cx);
        table.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Brings table column `col` into view. A pinned one is in view already:
    /// asking the table for it would scroll the others back to the first.
    pub(crate) fn show_column(table: &mut TableState<Self>, col: usize, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        if !grid.data_col(col).is_some_and(|c| grid.is_pinned(c)) {
            table.scroll_to_col(col, cx);
        }
    }

    /// Keeps where the chosen cell is, for [`Self::starting_place`].
    pub(crate) fn note_chosen(table: &Entity<TableState<Self>>, cx: &mut gpui_kit::App) {
        let state = table.read(cx);
        let Some(cell) = state.selected_cell() else { return };
        if state.delegate().last_place != Some(cell) {
            table.update(cx, |t, _| t.delegate_mut().last_place = Some(cell));
        }
    }

    /// The place goes on to the grid that replaces `old` (a table query run
    /// again), keyboard or not.
    pub(crate) fn carry_place(old: &Entity<TableState<Self>>, table: &Entity<TableState<Self>>, cx: &mut gpui_kit::App) {
        let last = old.read(cx).delegate().last_place;
        table.update(cx, |t, _| t.delegate_mut().last_place = last);
    }

    /// Where an arrow starts with no cell chosen: the last one chosen, as far
    /// as it is still in the rows, else the first row's first cell.
    pub(crate) fn starting_place(&self) -> (usize, usize) {
        let (lead, last_row) = (self.lead(), self.row_count().saturating_sub(1));
        let last_col = lead + self.view.len().saturating_sub(1);
        self.last_place.map_or((0, lead), |(row, col)| (row.min(last_row), col.clamp(lead, last_col)))
    }

    /// Moves the keyboard here from `from` when this grid is next drawn, if
    /// `from` still has it then.
    pub(crate) fn take_keys_when_drawn(&mut self, from: gpui_kit::FocusHandle) {
        self.keys_from = Some(from);
    }

    pub(crate) fn awaits_keys(&self) -> bool {
        self.keys_from.is_some()
    }

    /// Where the keyboard is still to come from.
    pub(crate) fn keys_owed(&self) -> Option<&gpui_kit::FocusHandle> {
        self.keys_from.as_ref()
    }

    /// What [`Self::take_keys_when_drawn`] asked for, once.
    pub(crate) fn take_keys_from(&mut self) -> Option<gpui_kit::FocusHandle> {
        self.keys_from.take()
    }

    /// [`Self::go_to`] by a button: what is being typed is kept before the
    /// cell is left.
    pub(crate) fn jump_to(table: &mut TableState<Self>, row: usize, col: Option<usize>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        table.delegate_mut().commit_edit(cx);
        Self::go_to(table, row, col, window, cx);
    }

    /// The next change after the selected cell (`forward` false: the one
    /// before), row by row, then column by column; it wraps.
    pub(crate) fn step_change(table: &mut TableState<Self>, forward: bool, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let places = grid.places();
        // View row, table column (none: the row as a whole), data row and column.
        let mut stops: Vec<(usize, Option<usize>, usize, Option<usize>)> = Vec::new();
        for spot in &places.spots {
            let mut cells: Vec<(usize, usize)> = spot.cols.iter().filter_map(|&c| Some((grid.table_col(c)?, c))).collect();
            cells.sort_unstable();
            if spot.kind == DiffKind::Delete || spot.cols.is_empty() {
                stops.push((spot.at, None, spot.row, None));
            } else {
                stops.extend(cells.into_iter().map(|(t, c)| (spot.at, Some(t), spot.row, Some(c))));
            }
        }
        let here = table.selected_cell().or_else(|| table.selected_row().map(|r| (r, 0)));
        let stop = match (here, forward) {
            (None, true) => stops.first(),
            (None, false) => stops.last(),
            (Some((r, c)), true) => stops.iter().find(|s| s.0 > r || (s.0 == r && s.1.is_some_and(|t| t > c))).or_else(|| stops.first()),
            (Some((r, c)), false) => stops.iter().rev().find(|s| s.0 < r || (s.0 == r && s.1.is_some_and(|t| t < c))).or_else(|| stops.last()),
        };
        let Some(&(_, _, row, col)) = stop else { return };
        Self::go_to(table, row, col, window, cx);
    }
}
