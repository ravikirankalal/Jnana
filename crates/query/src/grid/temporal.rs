//! A date, time, timestamp or interval column always shows its whole value:
//! the longest value each has held is kept (lengths alone, of new rows alone),
//! and the column is widened when that outgrows it. It never narrows, and a
//! column the user sized is left as they made it.
//!
//! Not here: the other columns' widths ([`super::columns`]).

use super::*;

/// What a temporal column's width is worked out from, measured when the
/// columns were last sized.
#[derive(Debug, Clone, Copy)]
pub(super) struct TemporalSize {
    /// One character of the cells' monospace text.
    pub char_width: Pixels,
    pub padding: Pixels,
    /// What a committed change's tick takes of a cell beyond its padding.
    pub tick: Pixels,
    /// The same for a foreign key's arrow, at a pointed or selected cell.
    pub way: Pixels,
    pub scale: f32,
}

#[derive(Debug, Default)]
pub(super) struct Temporal {
    /// Characters of the longest value seen, by data column.
    longest: Vec<usize>,
    pub size: Option<TemporalSize>,
    /// Columns whose width is the user's.
    pub by_user: BTreeSet<usize>,
}

fn length(value: &str) -> usize {
    value.lines().next().unwrap_or("").chars().count()
}

impl ResultsGrid {
    fn is_temporal(&self, c: usize) -> bool {
        self.columns.get(c).is_some_and(|column| column.kind == ValueKind::Temporal)
    }

    /// The longest value column `c` has held, in characters; 0 for a column
    /// that is not temporal.
    pub(super) fn temporal_longest(&self, c: usize) -> usize {
        self.temporal.longest.get(c).copied().unwrap_or(0)
    }

    pub(super) fn note_temporal(&mut self, c: usize, value: Option<&str>) {
        let Some(value) = value.filter(|_| self.is_temporal(c)) else { return };
        let n = self.columns.len();
        self.temporal.longest.resize(n, 0);
        let kept = &mut self.temporal.longest[c];
        *kept = (*kept).max(length(value));
    }

    /// New rows, row-major: only their temporal cells are read.
    pub(super) fn note_temporal_rows(&mut self, cells: &[Option<Box<str>>]) {
        let n = self.columns.len();
        let temporal: Vec<usize> = (0..n).filter(|c| self.is_temporal(*c)).collect();
        if temporal.is_empty() {
            return;
        }
        self.temporal.longest.resize(n, 0);
        for row in cells.chunks_exact(n) {
            for &c in &temporal {
                if let Some(value) = &row[c] {
                    let kept = &mut self.temporal.longest[c];
                    // Bytes bound characters: most values need no counting.
                    if value.len() > *kept {
                        *kept = (*kept).max(length(value));
                    }
                }
            }
        }
    }

    /// The width that shows column `c`'s longest value and what may stand
    /// beside it in a cell.
    pub(super) fn temporal_width(&self, c: usize) -> Option<Pixels> {
        let size = self.temporal.size?;
        let longest = self.temporal_longest(c);
        if longest == 0 {
            return None;
        }
        let ticked = self.edit.as_ref().is_some_and(|edit| edit.committed.iter().any(|(_, col)| *col == c));
        let extra = match (ticked, self.has_way_column(c)) {
            (true, true) => size.tick.max(size.way),
            (true, false) => size.tick,
            (false, true) => size.way,
            (false, false) => Pixels::ZERO,
        };
        let width = size.char_width * longest as f32 + size.padding + extra;
        Some(px((f32::from(width) * size.scale).ceil() / size.scale))
    }

    /// Widens the temporal columns a longer value has outgrown, keeping every
    /// other width as it stands. Cheap when nothing grew: a look at each shown
    /// column.
    pub(crate) fn fit_temporal(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        if grid.temporal.size.is_none() {
            return;
        }
        // Values typed and not yet in the rows.
        let typed: Vec<(usize, String)> = grid
            .edit
            .iter()
            .flat_map(|edit| edit.marks.iter())
            .filter_map(|((_, c), mark)| Some((*c, mark.typed.as_ref()?.as_ref()?.clone())))
            .collect();
        let grid = table.delegate_mut();
        for (c, value) in typed {
            grid.note_temporal(c, Some(&value));
        }
        let lead = grid.lead();
        let shown: Vec<(usize, usize)> = (lead..lead + grid.view.len()).filter_map(|ix| Some((ix, grid.data_col(ix)?))).collect();
        let now: Vec<(usize, Pixels)> = shown.iter().filter_map(|&(ix, c)| Some((c, table.col_width(ix)?))).collect();
        let grid = table.delegate_mut();
        let mut grown = Vec::new();
        for &(c, width) in &now {
            if !grid.is_temporal(c) {
                continue;
            }
            // Any width but the one given was dragged (or fitted) by the user.
            if (width - grid.widths[c]).abs() > px(0.5) {
                grid.temporal.by_user.insert(c);
            }
            if let Some(need) = grid.temporal_width(c)
                && need > width
                && !grid.temporal.by_user.contains(&c)
            {
                grown.push((c, need));
            }
        }
        if grown.is_empty() {
            return;
        }
        for (c, width) in now.into_iter().chain(grown) {
            grid.widths[c] = width;
        }
        table.refresh(cx);
        cx.notify();
    }
}
