//! The seam through which the app gives a Terminal tab the query tab's
//! results grid (phase 25, board `terminal-result-grid`): a global factory
//! the app installs, which turns a block's rows into a mounted grid the tab
//! keeps per block and draws.
//!
//! The grid itself (`jnana_query::ResultsGrid` in a `DataTable`) cannot be
//! named here: `jnana-query` depends on this crate (for what may carry a
//! name), so a dependency back would be a cycle. With no factory installed
//! (a headless test of this crate) a block keeps its printed text.
//!
//! Not here: the grid's behaviour (`jnana-query`), where it sits in a block
//! and its bar (`tab/view/result_grid.rs`), installing the factory (`jnana-app`).

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Global, Pixels, Window, px};
use jnana_db::ResultSet;

/// A grid built for one block's rows: a way to draw it again each frame,
/// and the exact height its rows need, so the block can give it that and
/// nothing inside it ever scrolls up and down.
#[derive(Clone)]
pub struct MountedGrid {
    element: Rc<dyn Fn() -> AnyElement>,
    header: Pixels,
    row: Pixels,
}

impl MountedGrid {
    /// `element` builds the grid's element (it holds the grid's state);
    /// `header` is the height of its header and `row` of each row, as the
    /// grid draws them (the table's own pixel sizes, not rems).
    pub fn new(element: impl Fn() -> AnyElement + 'static, header: Pixels, row: Pixels) -> Self {
        Self { element: Rc::new(element), header, row }
    }

    pub(crate) fn element(&self) -> AnyElement {
        (self.element)()
    }

    /// The height `rows` rows need, with a few pixels over so the grid's
    /// own vertical scroller never has anything to scroll (its wheel then
    /// goes on to the transcript).
    pub(crate) fn height(&self, rows: usize) -> Pixels {
        self.header + self.row * rows as f32 + px(4.)
    }
}

type Mount = Rc<dyn Fn(ResultSet, &mut Window, &mut App) -> MountedGrid>;

/// Builds a [`MountedGrid`] from a result set; installed by the app.
#[derive(Clone)]
pub struct ResultGridFactory(Mount);

impl Global for ResultGridFactory {}

impl ResultGridFactory {
    pub fn new(mount: impl Fn(ResultSet, &mut Window, &mut App) -> MountedGrid + 'static) -> Self {
        Self(Rc::new(mount))
    }

    /// Makes this the factory every Terminal tab uses.
    pub fn install(self, cx: &mut App) {
        cx.set_global(self);
    }

    pub(crate) fn mount(&self, rows: ResultSet, window: &mut Window, cx: &mut App) -> MountedGrid {
        (self.0)(rows, window, cx)
    }
}
