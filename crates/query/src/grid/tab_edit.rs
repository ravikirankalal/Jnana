//! Tab and Shift-Tab from the cell being typed into: keep its value and type
//! into the next (or previous) cell that can be, along the row and on to the
//! next one.
//!
//! Not here: what opening a cell does and which cells it refuses
//! (`editing`), binding the keys on the cell editor (`delegate`).

use super::*;

impl ResultsGrid {
    /// Keeps what was typed and opens the next cell (`back`: the previous
    /// one), scrolled into view. Past the grid's last or first cell the
    /// editor closes and the grid has the keyboard. Never adds a row.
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
            let (row, col) = (at / width, lead + at % width);
            // A cell that can't be typed into opens nothing.
            table.delegate_mut().begin_edit(row, col, window, cx);
            if table.delegate().editor.is_some() {
                table.scroll_to_row(row, cx);
                table.scroll_to_col(col, cx);
                break;
            }
        }
        cx.notify();
    }

    /// The table row and column of the cell being typed into.
    fn editor_position(&self) -> Option<(usize, usize)> {
        match self.editor.as_ref()?.cell {
            EditCell::Fetched(r, c) => Some((self.view_row(r)?, self.table_col(c)?)),
            EditCell::New(ix, c) => Some((self.order.len() + ix, self.table_col(c)?)),
        }
    }
}
