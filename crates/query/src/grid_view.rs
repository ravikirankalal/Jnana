//! A results grid as a view of its own, embedded cached: a frame provoked
//! elsewhere in the window (typing in the editor or the Terminal's prompt, a
//! hover or a scroll in another pane) reuses what the grid last drew instead
//! of building every visible cell again.
//!
//! What draws it again, which is all it reads:
//! - its `TableState` (rows, order, pins, edits, find hits, marks, header
//!   menus, column widths, selection, scroll), observed here and, while the
//!   grid is live, a view inside this one;
//! - a hover, the scrollbar, the cell editor's input and the header's menu,
//!   which notify views inside this one;
//! - whether the pointer is at it (the child [`pointing`]);
//! - the preferences (types under the headers) and the theme, observed here;
//! - its size and place, and the frames gpui redraws whole (a focus change,
//!   a tooltip, keys after the pointer).
//!
//! A grid is live while something is at it: the pointer, the focus, a
//! selection, an edit, an open menu, or a reader of the accessibility tree.
//! Otherwise a query or table tab's grid draws plain headers (no ⌄, no
//! tooltips), and a block's grid is not a table at all but a still picture of
//! it (`crate::grid`'s `StillGrid`), which hands a press or a sideways wheel
//! on to the live one.
//!
//! A block's grid with none of its place on screen is not drawn at all
//! (`jnana_ui::system::WhenSeen`), unless the user is at it.
//!
//! A change to the grid's delegate without `cx.notify()` on the table would
//! leave the screen stale. And the kit's table chooses its header's columns
//! from the width it had the frame before, so a new width gets one more
//! frame.
//!
//! Not here: what the grid draws ([`crate::grid`]), where it sits
//! (`tab/output_ui.rs`, a Terminal block's in [`crate::mounted`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, MouseUpEvent, ParentElement as _, Pixels,
    PlatformInput, Render, RenderOnce, StyleRefinement, Styled as _, Subscription, Window, div, px, rems,
};
use jnana_ui::AppPrefs;
use jnana_ui::system::WhenSeen;

use crate::grid::{ResultsGrid, StillGrid, Wake, can_be_still};

mod pointing;
use pointing::{Pointing, follow};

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
        let held = table.clone();
        // Made here, drawn or not, so it keeps what it knows.
        let view = window.use_keyed_state(key, cx, |_, cx| GridView::new(table, host, cx));
        // Not cached while something reads the accessibility tree (a screen
        // reader, the automation tools): gpui leaves a reused view's nodes
        // out of the tree.
        if window.is_a11y_active() {
            return view.into_any_element();
        }
        // A block's grid is not drawn while none of it shows, unless the
        // user is at it.
        let keep = matches!(host, Host::Block { .. }) && in_use(&held, window, cx);
        let cached = view.cached(StyleRefinement::default().size_full()).into_any_element();
        match host {
            Host::Tab => cached,
            Host::Block { .. } => WhenSeen::new(cached).keep(keep).into_any_element(),
        }
    }
}

/// Whether the grid holds the keyboard, a selection, a menu or an editor.
fn in_use(table: &Entity<TableState<ResultsGrid>>, window: &Window, cx: &App) -> bool {
    if table.focus_handle(cx).contains_focused(window, cx) {
        return true;
    }
    let table = table.read(cx);
    table.selected_cell().is_some()
        || table.selected_row().is_some()
        || table.right_clicked_row().is_some()
        || table.right_clicked_cell().is_some()
        || table.delegate().has_input()
        || table.delegate().holds_menu(window, cx)
}

#[cfg(test)]
thread_local! {
    static DRAWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DRAWN_AT: std::cell::RefCell<Vec<gpui_kit::Bounds<Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIDTH_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where grids were drawn since this was last asked, on this test's thread.
#[cfg(test)]
pub(crate) fn take_drawn() -> Vec<gpui_kit::Bounds<Pixels>> {
    DRAWN_AT.with(std::cell::RefCell::take)
}

/// Frames grids have asked for after a new width, on this test's thread.
#[cfg(test)]
pub(crate) fn width_frames() -> usize {
    WIDTH_FRAMES.with(std::cell::Cell::get)
}

/// Times a grid was drawn on this test's thread.
#[cfg(test)]
pub(crate) fn draws() -> usize {
    DRAWS.with(std::cell::Cell::get)
}

struct GridView {
    table: Entity<TableState<ResultsGrid>>,
    host: Host,
    pointing: Entity<Pointing>,
    /// The width it was last drawn at, live or still.
    width: Option<Pixels>,
    /// The width the live table was last drawn at: what it knows.
    table_width: Option<Pixels>,
    _watch: [Subscription; 4],
}

impl GridView {
    fn new(table: Entity<TableState<ResultsGrid>>, host: Host, cx: &mut Context<Self>) -> Self {
        let pointing = cx.new(|_| Pointing::default());
        // A cached view is not drawn for what it reads outside itself; a
        // still grid has no table inside it.
        let watch = [
            cx.observe_global::<AppPrefs>(|_, cx| cx.notify()),
            cx.observe_global::<Theme>(|_, cx| cx.notify()),
            cx.observe(&table, |_, _, cx| cx.notify()),
            cx.observe(&pointing, |_, _, cx| cx.notify()),
        ];
        Self { table, host, pointing, width: None, table_width: None, _watch: watch }
    }
}

/// Makes a still grid's press or sideways wheel count: the grid goes live,
/// is drawn, and gets it.
fn wake(pointing: Entity<Pointing>) -> Wake {
    Rc::new(move |input: PlatformInput, released: Rc<Cell<Option<MouseUpEvent>>>, window: &mut Window, cx: &mut App| {
        pointing.update(cx, |p, cx| p.set(true, cx));
        window.defer(cx, move |window, cx| {
            // Twice: the kit lays a new table's header out from the frame
            // before.
            for _ in 0..2 {
                window.refresh();
                window.draw(cx).clear(cx);
            }
            window.dispatch_event(input, cx);
            if let Some(up) = released.take() {
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            }
        });
    })
}

impl Render for GridView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        DRAWS.with(|d| d.set(d.get() + 1));
        let at_it = self.pointing.read(cx).on() || window.is_a11y_active() || in_use(&self.table, window, cx);
        let live = match self.host {
            // The large grid is always a table; its headers are plain.
            Host::Tab => {
                self.table.update(cx, |t, _| t.delegate_mut().set_live(at_it));
                true
            }
            Host::Block { .. } => at_it || !can_be_still(self.table.read(cx), self.width, window.rem_size(), cx),
        };
        let grid = match self.host {
            Host::Block { header } if !live => div()
                .size_full()
                // The keyboard lands on it, which makes it live.
                .track_focus(&self.table.focus_handle(cx))
                .child(StillGrid::new(&self.table, header, wake(self.pointing.clone())))
                .into_any_element(),
            host => {
                let table = DataTable::new(&self.table)
                    .with_size(self.table.read(cx).delegate().row_size())
                    // The grid stripes its own rows (`render_tr`), so the
                    // space under the last row stays plain.
                    .stripe(false)
                    .bordered(false);
                match host {
                    Host::Tab => {
                        let grid = self.table.read(cx).delegate();
                        let has_pins = grid.has_pins();
                        // 30 px, one line of names; two lines when types
                        // show under them. A table tab's headers: the marks'
                        // two lines, types always (DS22).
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
                            .into_any_element()
                    }
                    Host::Block { header } => table.header_row_height(header).accessibility_label("Result grid").into_any_element(),
                }
            }
        };
        let view = cx.entity();
        div().relative().size_full().child(grid).child(follow(&self.pointing)).on_prepaint(move |bounds, window, cx| {
            #[cfg(test)]
            DRAWN_AT.with(|d| d.borrow_mut().push(bounds));
            let width = Some(bounds.size.width);
            let again = view.update(cx, |this, cx| {
                let moved = std::mem::replace(&mut this.width, width) != width;
                if live {
                    std::mem::replace(&mut this.table_width, width) != width
                } else {
                    // A scrollbar that must show makes it live.
                    moved && !can_be_still(this.table.read(cx), width, window.rem_size(), cx)
                }
            });
            if again {
                // Drawn off screen: nothing to put right.
                let seen = window.content_mask().bounds.intersect(&bounds);
                if seen.size.width <= px(0.) || seen.size.height <= px(0.) {
                    return;
                }
                #[cfg(test)]
                WIDTH_FRAMES.with(|n| n.set(n.get() + 1));
                let id = view.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(id));
            }
        })
    }
}
