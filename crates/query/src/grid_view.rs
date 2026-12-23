//! A results grid as a view of its own, embedded cached: a frame provoked
//! elsewhere in the window (typing in the editor or the Terminal's prompt, a
//! hover or a scroll in another pane) reuses what the grid last drew instead
//! of building every visible cell again.
//!
//! What draws it again, which is all it reads:
//! - its `TableState` (rows, order, pins, edits, find hits, marks, header
//!   menus, column widths, selection, scroll): every change notifies the
//!   table, a view inside this one, so this one is drawn with it;
//! - a hover, the scrollbar, the cell editor's input and the header's menu,
//!   which notify views inside this one;
//! - the preferences (types under the headers) and the theme, observed here;
//! - its size and place, and the frames gpui redraws whole (a focus change,
//!   a tooltip, keys after the pointer).
//!
//! A change to the grid's delegate without `cx.notify()` on the table would
//! leave the screen stale. And the kit's table chooses its header's columns
//! from the width it had the frame before, so a new width gets one more
//! frame.
//!
//! Not here: what the grid draws ([`crate::grid`]), where it sits
//! (`tab/output_ui.rs`, a Terminal block's in [`crate::mounted`]).

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{App, Context, Entity, IntoElement, ParentElement as _, Pixels, Render, RenderOnce, StyleRefinement, Styled as _, Subscription, Window, div, rems};
use jnana_ui::AppPrefs;

use crate::grid::ResultsGrid;

/// Where a grid sits: the two differ in their header and name.
#[derive(Clone, Copy)]
enum Host {
    /// A query or table tab's output.
    Tab,
    /// A Terminal block, which sized its box from this header.
    Block { header: Pixels },
}

/// The element a host draws each frame; the view it keeps lives as long as
/// the grid is drawn.
#[derive(IntoElement)]
pub(crate) struct CachedGrid {
    table: Entity<TableState<ResultsGrid>>,
    host: Host,
}

impl CachedGrid {
    pub(crate) fn tab(table: &Entity<TableState<ResultsGrid>>) -> Self {
        Self { table: table.clone(), host: Host::Tab }
    }

    pub(crate) fn block(table: &Entity<TableState<ResultsGrid>>, header: Pixels) -> Self {
        Self { table: table.clone(), host: Host::Block { header } }
    }
}

impl RenderOnce for CachedGrid {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { table, host } = self;
        let key = ("cached-grid", table.entity_id());
        let view = window.use_keyed_state(key, cx, |_, cx| GridView::new(table, host, cx));
        // Not cached while something reads the accessibility tree (a screen
        // reader, the automation tools): gpui leaves a reused view's nodes
        // out of the tree.
        if window.is_a11y_active() {
            return view.into_any_element();
        }
        view.cached(StyleRefinement::default().size_full()).into_any_element()
    }
}

#[cfg(test)]
thread_local! {
    static DRAWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Times a grid was drawn on this test's thread.
#[cfg(test)]
pub(crate) fn draws() -> usize {
    DRAWS.with(std::cell::Cell::get)
}

struct GridView {
    table: Entity<TableState<ResultsGrid>>,
    host: Host,
    /// The width it was last drawn at.
    width: Option<Pixels>,
    _watch: [Subscription; 2],
}

impl GridView {
    fn new(table: Entity<TableState<ResultsGrid>>, host: Host, cx: &mut Context<Self>) -> Self {
        // A cached view is not drawn for what it reads outside itself.
        let watch = [cx.observe_global::<AppPrefs>(|_, cx| cx.notify()), cx.observe_global::<Theme>(|_, cx| cx.notify())];
        Self { table, host, width: None, _watch: watch }
    }
}

impl Render for GridView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        DRAWS.with(|d| d.set(d.get() + 1));
        let table = DataTable::new(&self.table)
            .small()
            // The grid stripes its own rows (`render_tr`), so the space under
            // the last row stays plain.
            .stripe(false)
            .bordered(false);
        let table = match self.host {
            Host::Tab => {
                let grid = self.table.read(cx).delegate();
                let has_pins = grid.has_pins();
                // 30 px, one line of names; two lines when types show under
                // them. A table tab's headers: the marks' two lines, types
                // always (DS22).
                let header = if grid.header_marks().is_some() {
                    rems(3.25)
                } else if AppPrefs::global(cx).is_show_column_types() {
                    rems(2.5)
                } else {
                    rems(2.)
                };
                table
                    .header_row_height(header.to_pixels(cx.theme().font_size))
                    // The row numbers need no edge; pinned columns do.
                    .fixed_cols_border(has_pins)
                    .accessibility_label("Query results")
            }
            Host::Block { header } => table.header_row_height(header).accessibility_label("Result grid"),
        };
        let view = cx.entity();
        div().relative().size_full().child(table).on_prepaint(move |bounds, window, cx| {
            let width = Some(bounds.size.width);
            if view.update(cx, |this, _| std::mem::replace(&mut this.width, width) != width) {
                let id = view.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(id));
            }
        })
    }
}
