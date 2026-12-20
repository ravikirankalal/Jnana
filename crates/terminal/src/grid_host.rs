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

use gpui_kit::{AnyElement, App, Global, Window};
use jnana_db::ResultSet;

/// A grid built for one block's rows: a way to draw it again each frame.
#[derive(Clone)]
pub struct MountedGrid {
    element: Rc<dyn Fn() -> AnyElement>,
}

impl MountedGrid {
    /// `element` builds the grid's element (it holds the grid's state).
    pub fn new(element: impl Fn() -> AnyElement + 'static) -> Self {
        Self { element: Rc::new(element) }
    }

    pub(crate) fn element(&self) -> AnyElement {
        (self.element)()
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
