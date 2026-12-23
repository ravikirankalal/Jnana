//! Gives Terminal tabs the query tab's results grid (phase 25, board
//! `terminal-result-grid`): installs `jnana_query::mounted_grid` as the
//! factory. The terminal cannot name the grid itself (the query crate
//! depends on it), so the app, which knows both, connects them.
//!
//! Not here: the grid and how a block sets it up (`jnana-query`), where it
//! sits in a block, its bar and what a result with no rows says
//! (`jnana-terminal`'s `tab/view/result_grid.rs`).

use gpui_kit::App;
use jnana_terminal::grid_host::ResultGridFactory;

/// Installs the factory every Terminal tab draws its result grids with.
pub fn init(cx: &mut App) {
    ResultGridFactory::new(jnana_query::mounted_grid).install(cx);
}
