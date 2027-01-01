//! The results grid as a block holds it: a Terminal tab's (installed by the
//! app as its grid factory), sized to its rows. A query tab's Activity prints
//! its results and holds no grid.
//!
//! Not here: the grid's behaviour (`grid`), where it sits in a block and its
//! bar (the screens).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::table::TableState;
use gpui_kit::{App, AppContext as _, IntoElement as _, Pixels, Window, rems};
use jnana_db::ResultSet;
use jnana_terminal::grid_host::MountedGrid;
use jnana_ui::AppPrefs;
use jnana_ui::system::UNIT_ROW;

use crate::grid::ResultsGrid;
use crate::grid_view::CachedGrid;

/// A block's header: one row of the block's, the names; with the column types
/// preference, two lines, each name's type under it.
pub(crate) fn block_header(cx: &App) -> Pixels {
    let lines = if AppPrefs::global(cx).is_show_column_types() { 2.5 } else { UNIT_ROW };
    rems(lines).to_pixels(cx.theme().font_size)
}

/// A grid for `rows`, whose box the block sizes to the rows it shows. Its
/// rows are compact whatever their count.
pub fn mounted_grid(rows: ResultSet, window: &mut Window, cx: &mut App) -> MountedGrid {
    let mut grid = ResultsGrid::new(rows, window, cx);
    grid.set_compact(true);
    // A block has no room under it for the panel of a whole value.
    grid.without_panel();
    let row = grid.row_size().table_row_height();
    // A result with no rows: the block says "No results found" itself, in a
    // row under the grid's box, so the grid draws its header and no "No
    // rows" body.
    grid.set_empty_state(false);
    // What the table's own scroller cannot fit: the block grows the box by
    // it, so a wrong estimate never clips a row.
    let overflow = grid.overflow.clone();
    let table = cx.new(|cx| TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true));
    MountedGrid::new(move || CachedGrid::block(&table).into_any_element(), block_header, row, move || overflow.get())
}
