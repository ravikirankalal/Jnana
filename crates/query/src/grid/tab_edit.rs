//! Moving from the cell being typed into: Tab and Shift-Tab along the row and
//! on to the next one, Enter and the arrows down and up its column; the value
//! is kept and the next cell that takes typing opens.
//!
//! Not here: what opening a cell does and which cells it refuses
//! (`editing`), binding the keys on the cell editor (`delegate`).

use super::*;

impl ResultsGrid {
    /// Keeps what was typed and opens the next cell (`back`: the previous
    /// one), scrolled into view. Past the grid's last or first cell the
    /// editor closes and the grid has the keyboard.
    pub(super) fn tab_from_cell(table: &mut TableState<Self>, back: bool, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let Some((row, col)) = grid.editor_position() else { return };
        let (lead, width, rows) = (grid.lead(), grid.view.len(), grid.table_rows());
        let mut at = row * width + (col - lead);
        table.delegate_mut().commit_edit(cx);
        loop {
            let next = if back { at.checked_sub(1) } else { Some(at + 1).filter(|n| *n < rows * width) };
            let Some(next) = next else {
                table.focus_handle(cx).focus(window, cx);
                break;
            };
            at = next;
            // A cell that can't be typed into opens nothing.
            if Self::open_at(table, at / width, lead + at % width, window, cx) {
                break;
            }
        }
        cx.notify();
    }

    /// Keeps what was typed and opens the cell below (`down` false: above).
    /// At the last row, or the first, the cell stays selected.
    pub(super) fn step_from_cell(table: &mut TableState<Self>, down: bool, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let Some((row, col)) = grid.editor_position() else { return };
        let rows = grid.table_rows();
        table.delegate_mut().commit_edit(cx);
        let mut at = row;
        loop {
            let next = if down { Some(at + 1).filter(|n| *n < rows) } else { at.checked_sub(1) };
            let Some(next) = next else {
                table.set_selected_cell(row, col, cx);
                table.focus_handle(cx).focus(window, cx);
                break;
            };
            at = next;
            if Self::open_at(table, at, col, window, cx) {
                break;
            }
        }
        cx.notify();
    }

    /// The table row and column of the cell being typed into.
    /// The data row and data column being typed into.
    pub(crate) fn typing_cell(&self) -> Option<(usize, usize)> {
        self.editor.as_ref().map(|e| e.cell)
    }

    pub(super) fn editor_position(&self) -> Option<(usize, usize)> {
        let (r, c) = self.editor.as_ref()?.cell;
        Some((self.view_row(r)?, self.table_col(c)?))
    }
}
