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

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{AnyElement, App, Global, Pixels, Window, px};
use jnana_db::ResultSet;

/// A grid built for one block's rows: a way to draw it again each frame,
/// and the exact height its rows need, so the block can give it that and
/// nothing inside it ever scrolls up and down.
#[derive(Clone)]
pub struct MountedGrid {
    element: Rc<dyn Fn() -> AnyElement>,
    header: Rc<dyn Fn(&App) -> Pixels>,
    row: Pixels,
    /// How far the grid's rows reach past its box, as the grid itself last
    /// laid them out (its scroller's maximum offset): 0 when they all fit.
    overflow: Rc<dyn Fn() -> Pixels>,
    /// What the box has had to grow by, learned from `overflow`.
    learned: Rc<Cell<Pixels>>,
    /// The `overflow` last acted on (a reading is stale until the next
    /// paint, and must not be counted twice).
    last_seen: Rc<Cell<Pixels>>,
}

impl MountedGrid {
    /// `element` builds the grid's element (it holds the grid's state);
    /// `header` is the height of its header now (it follows a preference) and
    /// `row` of each row, as the grid draws them (the table's own pixel
    /// sizes, not rems); `overflow` reads how far its rows reach past its box
    /// (its scroller's maximum offset), which corrects any estimate in
    /// `header` and `row`.
    pub fn new(element: impl Fn() -> AnyElement + 'static, header: impl Fn(&App) -> Pixels + 'static, row: Pixels, overflow: impl Fn() -> Pixels + 'static) -> Self {
        Self { element: Rc::new(element), header: Rc::new(header), row, overflow: Rc::new(overflow), learned: Rc::new(Cell::new(px(0.))), last_seen: Rc::new(Cell::new(px(0.))) }
    }

    /// The grid, to draw this frame.
    pub fn element(&self) -> AnyElement {
        (self.element)()
    }

    /// The height `rows` rows need, and whether it just grew (the grid
    /// reported rows past its box, so another frame should draw it at the
    /// new height). The estimate is only a start: whatever the grid says
    /// it cannot fit is added, so its inner scroller ends with nothing to
    /// scroll whatever the real header and row heights are.
    pub fn height(&self, rows: usize, cx: &App) -> (Pixels, bool) {
        let over = (self.overflow)();
        let grew = over > px(0.5) && over != self.last_seen.get();
        self.last_seen.set(over);
        if grew {
            self.learned.set(self.learned.get() + over);
        }
        ((self.header)(cx) + self.row * rows as f32 + self.learned.get(), grew)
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
