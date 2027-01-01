//! Whether the open cell is still in sight: once it has scrolled out, its
//! field is no longer drawn and typing would reach nothing, so what it holds
//! is kept and the cell closes.
//!
//! Not here: what keeping does (`editing`), drawing the field (`open`).

use super::still::{fixed_count, widths};
use super::*;

impl ResultsGrid {
    /// Called once the grid, standing at `bounds`, has laid out: an open cell
    /// none of which shows is committed as an ordinary change, and the grid
    /// keeps the keyboard.
    pub(crate) fn settle_out_of_sight(table: &Entity<TableState<Self>>, bounds: gpui_kit::Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if !table.read(cx).delegate().is_typing() || in_sight(table.read(cx), bounds, cx) {
            return;
        }
        let table = table.clone();
        window.defer(cx, move |window, cx| {
            table.update(cx, |t, cx| {
                let had_keys = t.delegate().field_focused(window, cx);
                t.delegate_mut().commit_edit(cx);
                if had_keys {
                    t.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            })
        });
    }
}

/// Any part of the cell being typed into shows.
fn in_sight(table: &TableState<ResultsGrid>, bounds: gpui_kit::Bounds<Pixels>, cx: &App) -> bool {
    let grid = table.delegate();
    let Some((row, col)) = grid.editor_position() else { return true };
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
