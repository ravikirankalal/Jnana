//! Gives Terminal tabs the query tab's results grid (phase 25, board
//! `terminal-result-grid`): installs the factory that turns a block's rows
//! into a `jnana_query::ResultsGrid` in a data table, set up as the query
//! tab sets up its own. The terminal cannot name the grid itself (the query
//! crate depends on it), so the app, which knows both, connects them.
//!
//! Not here: the grid (`jnana-query`), where it sits in a block, its bar and
//! what a result with no rows says (`jnana-terminal`'s
//! `tab/view/result_grid.rs`).

use gpui_kit::component::Sizable as _;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::{App, AppContext as _, IntoElement as _, rems};
use jnana_terminal::grid_host::{MountedGrid, ResultGridFactory};

/// Installs the factory every Terminal tab draws its result grids with.
pub fn init(cx: &mut App) {
    ResultGridFactory::new(|rows, window, cx| {
        let mut grid = jnana_query::ResultsGrid::new(rows, window, cx);
        // A result with no rows: the terminal says "No results found" itself,
        // in a row under the grid's box (board `terminal-zero-row`), so the
        // grid draws its header and no "No rows" body.
        grid.set_empty_state(false);
        let table = cx.new(|cx| TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true));
        // Two lines of header: the name and, under it, its type.
        let header = rems(2.5).to_pixels(window.rem_size());
        // The small table's row height is a pixel size of the kit's.
        let row = gpui_kit::component::Size::Small.table_row_height();
        // What the table's own scroller reports it cannot fit: the terminal
        // grows the box by it, so a wrong estimate never clips a row.
        let scroll = table.read(cx).vertical_scroll_handle.clone();
        MountedGrid::new(
            move || DataTable::new(&table).small().stripe(false).bordered(false).header_row_height(header).accessibility_label("Result grid").into_any_element(),
            header,
            row,
            move || scroll.0.borrow().base_handle.max_offset().y,
        )
    })
    .install(cx);
}
