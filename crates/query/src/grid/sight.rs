//! Whether the open cell is still in sight: once it has scrolled out, or its
//! row or column is no longer shown, its field is no longer drawn and typing
//! would reach nothing, so what it holds is kept, the cell closes, and typing
//! goes on at the end of it until the selection moves.
//!
//! Not here: what keeping does (`editing`), drawing the field (`open`).

use super::editing::EditCell;
use super::still::{fixed_count, widths};
use super::*;

/// A cell closed because it went out of sight, not by the user.
#[derive(Clone, Copy)]
pub(super) struct LeftBehind {
    cell: EditCell,
    /// The selected cell it left: its view row and table column.
    at: (usize, usize),
}

impl ResultsGrid {
    /// Called once the grid, standing at `bounds`, has laid out: an open cell
    /// none of which shows is committed as an ordinary change, and the grid
    /// keeps the keyboard.
    pub(crate) fn settle_out_of_sight(table: &Entity<TableState<Self>>, bounds: gpui_kit::Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        // A value typed into in the panel doesn't depend on its cell showing.
        let grid = table.read(cx).delegate();
        if !grid.is_typing() || grid.typing_in_panel() || in_sight(table.read(cx), bounds, cx) {
            return;
        }
        let table = table.clone();
        window.defer(cx, move |window, cx| {
            table.update(cx, |t, cx| {
                let Some(cell) = t.delegate().typing_cell() else { return };
                let shown = t.delegate().editor_position();
                let had_keys = t.delegate().field_focused(window, cx);
                t.delegate_mut().commit_edit(cx);
                // The selection goes with the cell, which a new order may
                // have moved; it doesn't scroll.
                if let Some((row, col)) = shown {
                    t.set_selected_cell(row, col, cx);
                }
                let left = t.selected_cell().map(|at| LeftBehind { cell, at });
                t.delegate_mut().left_behind = left;
                if had_keys {
                    t.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            })
        });
    }

    /// The selection is now the cell `at`, or a row or nothing (`None`): away
    /// from a cell left behind, a key typed replaces again.
    pub(crate) fn selection_moved(&mut self, at: Option<(usize, usize)>) {
        if self.left_behind.is_some_and(|left| at != Some(left.at)) {
            self.left_behind = None;
        }
    }

    /// `text` typed while the selection is still on a cell left behind: it
    /// opens again, in view, with `text` added at its end. `None` when no
    /// such cell is selected. A cell that isn't shown takes nothing, and the
    /// key goes no further: it must not replace what stands in its place.
    pub(super) fn type_on(table: &mut TableState<Self>, text: &str, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<bool> {
        let left = table.delegate().left_behind?;
        if table.selected_cell() != Some(left.at) {
            return None;
        }
        let grid = table.delegate();
        let (Some(row), Some(col)) = (grid.view_row(left.cell.0), grid.table_col(left.cell.1)) else { return Some(true) };
        if !Self::open_at(table, row, col, window, cx) {
            return Some(true);
        }
        if let Some(editor) = table.delegate_mut().editor.as_mut() {
            editor.touched = true;
            let field = editor.field.clone();
            field.to_end(cx);
            field.replace(text.to_string(), window, cx);
        }
        Some(true)
    }
}

/// Any part of the cell being typed into shows.
fn in_sight(table: &TableState<ResultsGrid>, bounds: gpui_kit::Bounds<Pixels>, cx: &App) -> bool {
    let grid = table.delegate();
    // Its row filtered away, or its column hidden.
    let Some((row, col)) = grid.editor_position() else { return false };
    let list = table.vertical_scroll_handle.0.borrow().base_handle.clone();
    // Not laid out yet: nothing to judge by.
    if list.bounds().size.height <= px(0.) {
        return true;
    }
    let height = grid.row_size().table_row_height();
    let top = list.offset().y + height * row as f32;
    if top + height <= px(0.) || top >= list.bounds().size.height {
        return false;
    }
    let widths = widths(table, cx);
    let fixed = fixed_count(grid, widths.len());
    // The columns that stay at the left are always in sight.
    if col < fixed {
        return true;
    }
    let Some(width) = widths.get(col).copied() else { return true };
    let at = widths[..col].iter().copied().sum::<Pixels>() + table.horizontal_scroll_handle.offset().x;
    let edge = widths[..fixed].iter().copied().sum::<Pixels>();
    at + width > edge && at < bounds.size.width
}
