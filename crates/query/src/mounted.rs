//! The results grid as a block holds it: a Terminal tab's (installed by the
//! app as its grid factory) and a query tab's Activity, one way of setting
//! it up, sized to its rows.
//!
//! Not here: the grid's behaviour (`grid`), where it sits in a block and its
//! bar (the screens).

use gpui_kit::component::table::TableState;
use gpui_kit::{App, AppContext as _, IntoElement as _, Pixels, Window, rems};
use jnana_db::ResultSet;
use jnana_terminal::grid_host::MountedGrid;

use crate::grid::{COMPACT_ROW, ResultsGrid};
use crate::grid_view::CachedGrid;

/// Activity's results are compact whatever their count. The Terminal tab's
/// keep today's rows; `true` makes them compact too.
const TERMINAL_COMPACT: bool = false;

/// A block's header: two lines, the name and, under it, its type.
fn header_height(rem: Pixels) -> Pixels {
    rems(2.5).to_pixels(rem)
}

/// The box an Activity grid of `rows` rows will need, held until it is made.
pub(crate) fn estimated_height(rows: usize, rem: Pixels) -> Pixels {
    header_height(rem) + COMPACT_ROW.table_row_height() * rows as f32
}

/// A Terminal block's grid for `rows`.
pub fn mounted_grid(rows: ResultSet, window: &mut Window, cx: &mut App) -> MountedGrid {
    block_grid(rows, TERMINAL_COMPACT, window, cx)
}

/// An Activity block's grid for `rows`.
pub(crate) fn activity_grid(rows: ResultSet, window: &mut Window, cx: &mut App) -> MountedGrid {
    block_grid(rows, true, window, cx)
}

/// A grid for `rows`, whose box the block sizes to the rows it shows.
fn block_grid(rows: ResultSet, compact: bool, window: &mut Window, cx: &mut App) -> MountedGrid {
    let mut grid = ResultsGrid::new(rows, window, cx);
    grid.set_compact(compact);
    let row = grid.row_size().table_row_height();
    // A result with no rows: the block says "No results found" itself, in a
    // row under the grid's box, so the grid draws its header and no "No
    // rows" body.
    grid.set_empty_state(false);
    let table = cx.new(|cx| TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true));
    let header = header_height(window.rem_size());
    // What the table's own scroller reports it cannot fit: the block grows
    // the box by it, so a wrong estimate never clips a row.
    let scroll = table.read(cx).vertical_scroll_handle.clone();
    MountedGrid::new(
        move || CachedGrid::block(&table, header).into_any_element(),
        header,
        row,
        move || scroll.0.borrow().base_handle.max_offset().y,
    )
}
