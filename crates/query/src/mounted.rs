//! The results grid as a block holds it: a Terminal tab's (installed by the
//! app as its grid factory) and a query tab's Activity, one way of setting
//! it up, sized to its rows.
//!
//! Not here: the grid's behaviour (`grid`), where it sits in a block and its
//! bar (the screens).

use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::{App, AppContext as _, IntoElement as _, Pixels, Window, rems};
use jnana_db::ResultSet;
use jnana_terminal::grid_host::MountedGrid;

use crate::grid::ResultsGrid;
use crate::grid_view::CachedGrid;

/// The header and row heights a block's grid is drawn with.
fn measures(rem: Pixels) -> (Pixels, Pixels) {
    // Two lines of header: the name and, under it, its type.
    // The small table's row height is a pixel size of the kit's.
    (rems(2.5).to_pixels(rem), gpui_kit::component::Size::Small.table_row_height())
}

/// The box a grid of `rows` rows will need, held until it is made.
pub(crate) fn estimated_height(rows: usize, rem: Pixels) -> Pixels {
    let (header, row) = measures(rem);
    header + row * rows as f32
}

/// A grid for `rows`, whose box the block sizes to the rows it shows.
pub fn mounted_grid(rows: ResultSet, window: &mut Window, cx: &mut App) -> MountedGrid {
    let grid = ResultsGrid::new(rows, window, cx);
    mount(grid, window, cx)
}

/// [`mounted_grid`] over cells shared with their owner: a query tab's
/// Activity and its kept result.
pub(crate) fn mounted_shared_grid(columns: Vec<jnana_db::Column>, cells: Arc<Vec<Option<Box<str>>>>, window: &mut Window, cx: &mut App) -> MountedGrid {
    let grid = ResultsGrid::new_shared(columns, cells, window, cx);
    mount(grid, window, cx)
}

fn mount(mut grid: ResultsGrid, window: &mut Window, cx: &mut App) -> MountedGrid {
    // A result with no rows: the block says "No results found" itself, in a
    // row under the grid's box, so the grid draws its header and no "No
    // rows" body.
    grid.set_empty_state(false);
    let table = cx.new(|cx| TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true));
    let (header, row) = measures(window.rem_size());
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
