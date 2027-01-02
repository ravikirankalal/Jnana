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
//! - whether the pointer is at it and whether it scrolls (the child
//!   [`pointing`]);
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
//! A block's grid its log moves is still even with the focus or a selection.
//! While its own rows or columns scroll, any grid is that still picture,
//! whatever is at it, with the table's scrollbars and its hold on the wheel
//! laid over: until the scroll has rested, and at once on a press or a key (a
//! pointer move too, but not in the middle of a wheel gesture). A scroll is a
//! changed offset since the last draw, within the table's ends; not one a key
//! or a click made, nor a drag of the scrollbar. A grid with edit mode, an
//! agent's marks or an open header menu stays live ([`can_be_still`]).
//!
//! A block's grid is as tall as its rows and scrolls none of them: its live
//! table covers only the part that shows (the child [`windowed`]), and a
//! vertical wheel over that part makes it still and is dispatched again, so
//! the log takes it.
//!
//! A block's grid with none of its place on screen is not drawn at all
//! (`jnana_ui::system::WhenSeen`), unless the user is at it.
//!
//! A change to the grid's delegate without `cx.notify()` on the table would
//! leave the screen stale. And the kit's table chooses its header's columns
//! from the width it had the frame before, so a new width gets one more
//! frame.
//!
//! Over a tab's grid in edit mode lies the child [`edges`]: the buttons and
//! ticks for the changes out of view.
//!
//! Not here: what the grid draws ([`crate::grid`]), where it sits
//! (`tab/output_ui.rs`, a Terminal block's in [`crate::mounted`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::actions::{SelectDown, SelectNextColumn, SelectPrevColumn, SelectUp};
use gpui_kit::component::scroll::{ScrollableMask, Scrollbar};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{
    AnyElement, App, AppContext as _, Axis, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, KeystrokeEvent, MouseUpEvent,
    ParentElement as _, Pixels, PlatformInput, Render, RenderOnce, ScrollEvent, SharedString, StyleRefinement, Styled as _, Subscription, Window, div, point,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::AppPrefs;
use jnana_ui::system::{WhenSeen, docked_split};

use crate::grid::{ResultsGrid, StillGrid, Wake, barred, can_be_still, clamp_sideways, fixed_width, pointing_at, still_headers};

mod edges;
use edges::Edges;
mod pointing;
use pointing::{Pointing, follow, gestures};
mod windowed;
use windowed::{Wheel, Windowed};
mod whole_panel;

/// Where a grid sits: the two differ in their header and name.
#[derive(Clone, Copy)]
enum Host {
    /// A query or table tab's output.
    Tab,
    /// A Terminal block or Activity's, which sizes its box from the header
    /// and the rows ([`crate::mounted`]).
    Block,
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

    pub(crate) fn block(table: &Entity<TableState<ResultsGrid>>) -> Self {
        Self { table: table.clone(), host: Host::Block }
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
        let keep = matches!(host, Host::Block) && in_use(&held, window, cx);
        let cached = view.cached(StyleRefinement::default().size_full()).into_any_element();
        match host {
            Host::Tab => cached,
            Host::Block => WhenSeen::new(cached).keep(keep).into_any_element(),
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
    static DISPATCHED_AGAIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Wheels taken from a live table and dispatched again, on this test's thread.
#[cfg(test)]
pub(crate) fn dispatched_again() -> usize {
    DISPATCHED_AGAIN.with(std::cell::Cell::get)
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
    /// How far it was scrolled when it was last drawn.
    scrolled_to: Option<(Pixels, Pixels)>,
    /// A key reached it since then: a scroll it made is not a scrolling grid.
    keyed: bool,
    _watch: [Subscription; 5],
}

impl GridView {
    fn new(table: Entity<TableState<ResultsGrid>>, host: Host, cx: &mut Context<Self>) -> Self {
        let pointing = cx.new(|_| Pointing::default());
        // A still grid has no table to take a key, so it goes live first.
        let view = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            _ = view.update(cx, |this, cx| this.key(event, window, cx));
        });
        // A cached view is not drawn for what it reads outside itself; a
        // still grid has no table inside it.
        let watch = [
            cx.observe_global::<AppPrefs>(|_, cx| cx.notify()),
            cx.observe_global::<Theme>(|_, cx| cx.notify()),
            // Every change of the rows is told here: a temporal value longer
            // than its column widens it.
            cx.observe(&table, |_, table, cx| {
                table.update(cx, ResultsGrid::fit_temporal);
                cx.notify();
            }),
            cx.observe(&pointing, |_, _, cx| cx.notify()),
            keys,
        ];
        // What changed before this view was made.
        let made = table.clone();
        cx.defer(move |cx| made.update(cx, ResultsGrid::fit_temporal));
        Self { table, host, pointing, width: None, table_width: None, scrolled_to: None, keyed: false, _watch: watch }
    }

    /// A key with the grid focused: a scrolling grid is drawn live at once
    /// and then given it.
    fn key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.table.focus_handle(cx).contains_focused(window, cx) {
            return;
        }
        self.keyed = true;
        let pointing = self.pointing.read(cx);
        if !pointing.scrolling() && !pointing.carried() {
            return;
        }
        self.pointing.update(cx, |p, cx| p.set(p.on(), cx));
        cx.stop_propagation();
        let keystroke = event.keystroke.clone();
        window.defer(cx, move |window, cx| {
            draw_live(window, cx);
            window.dispatch_keystroke(keystroke, cx);
        });
    }
}

/// Draws the window now, for input that must reach a grid gone live.
fn draw_live(window: &mut Window, cx: &mut App) {
    // Twice: the kit lays a new table's header out from the frame before.
    for _ in 0..2 {
        window.refresh();
        window.draw(cx).clear(cx);
    }
}

/// How far the table is scrolled, sideways and down. Down, within its ends:
/// at an end the live list adds each wheel to its offset and takes it off
/// again only when next drawn, which is no scroll.
fn scrolled_to(table: &TableState<ResultsGrid>) -> (Pixels, Pixels) {
    let down = table.vertical_scroll_handle.0.borrow().base_handle.clone();
    (table.horizontal_scroll_handle.offset().x, down.offset().y.clamp(-down.max_offset().y, px(0.)))
}

/// The height of a query or table tab's header: 30 px, one line of names; two
/// lines when types show under them. A table tab's headers: the marks' two
/// lines, types always (DS22).
fn tab_header(grid: &ResultsGrid, cx: &App) -> Pixels {
    let header = if grid.header_marks().is_some() {
        rems(3.25)
    } else if AppPrefs::global(cx).is_show_column_types() {
        rems(2.5)
    } else {
        rems(2.)
    };
    header.to_pixels(cx.theme().font_size)
}

/// What a scrolling still grid keeps of the table around it: its scrollbars,
/// and its hold on the wheel while there is room to scroll. `down` for a grid
/// that scrolls its own rows.
fn scroll_layers(table: &TableState<ResultsGrid>, header: Pixels, own_rows: bool, cx: &App) -> Vec<AnyElement> {
    let (down, sideways) = (&table.vertical_scroll_handle, &table.horizontal_scroll_handle);
    let mut layers = vec![ScrollableMask::new(Axis::Horizontal, sideways).into_any_element()];
    let rows = own_rows && table.delegate().row_count() > 0;
    if rows {
        let base = down.0.borrow().base_handle.clone();
        layers.push(ScrollableMask::new(Axis::Vertical, &base).into_any_element());
    }
    layers.push(
        div()
            .absolute()
            .left(fixed_width(table, cx))
            .right_0()
            .bottom_0()
            .h(Scrollbar::width())
            .child(Scrollbar::horizontal(sideways).viewport_from_layout())
            .into_any_element(),
    );
    if rows {
        layers.push(
            div()
                .absolute()
                .top(header)
                .right_0()
                .bottom_0()
                .w(Scrollbar::width())
                .child(Scrollbar::vertical(down).viewport_from_layout())
                .into_any_element(),
        );
    }
    layers
}

/// Makes a still grid's press or sideways wheel count: the grid goes live,
/// is drawn, and gets it. A sideways drift in a gesture that began up or down
/// is left to what scrolls that way.
fn wake(pointing: Entity<Pointing>) -> Wake {
    Rc::new(move |input: PlatformInput, released: Rc<Cell<Option<MouseUpEvent>>>, window: &mut Window, cx: &mut App| {
        if matches!(input, PlatformInput::Scroll(_)) {
            if pointing.read(cx).down() {
                return;
            }
            cx.stop_propagation();
        }
        pointing.update(cx, |p, cx| p.set(true, cx));
        window.defer(cx, move |window, cx| {
            draw_live(window, cx);
            window.dispatch_event(input, cx);
            if let Some(up) = released.take() {
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            }
        });
    })
}

/// Takes a vertical wheel from a part of a table: the grid goes still, is
/// drawn, and the wheel is dispatched again, to whatever is around it.
fn wheeled(pointing: Entity<Pointing>) -> Wheel {
    Rc::new(move |event: ScrollEvent, window: &mut Window, cx: &mut App| {
        pointing.update(cx, |p, cx| p.wheeled(window, cx));
        // The still picture takes no wheel up or down, so this is heard once.
        window.defer(cx, move |window, cx| {
            #[cfg(test)]
            DISPATCHED_AGAIN.with(|n| n.set(n.get() + 1));
            draw_live(window, cx);
            window.dispatch_event(PlatformInput::Scroll(event), cx);
        });
    })
}

/// The arrows into the cells: the kit's table chooses rows and columns once
/// its selection is cleared, so an arrow with no cell chosen chooses one and a
/// keyboard alone reaches every cell: where one was last chosen, else the
/// first. With a row chosen, ← or → goes to its first value.
fn into_cells(table: &Entity<TableState<ResultsGrid>>, sideways: bool, window: &mut Window, cx: &mut App) {
    // A cell's field keeps its own arrows.
    if !table.focus_handle(cx).is_focused(window) {
        return;
    }
    let state = table.read(cx);
    let grid = state.delegate();
    if state.selected_cell().is_some() || grid.row_count() == 0 || grid.columns().is_empty() {
        return;
    }
    let (row, col) = match state.selected_row() {
        // ↑ and ↓ move a chosen row, as the table does.
        Some(_) if !sideways => return,
        Some(row) => (row, grid.lead()),
        None => grid.starting_place(),
    };
    table.update(cx, |t, cx| {
        t.set_selected_cell(row, col, cx);
        t.scroll_to_row(row, cx);
        ResultsGrid::show_column(t, col, cx);
    });
    cx.stop_propagation();
}

impl Render for GridView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        DRAWS.with(|d| d.set(d.get() + 1));
        if matches!(self.host, Host::Block) {
            // A block's rows never scroll; undo what the live list added.
            let down = self.table.read(cx).vertical_scroll_handle.0.borrow().base_handle.clone();
            down.set_offset(point(down.offset().x, px(0.)));
        }
        let now = scrolled_to(self.table.read(cx));
        let asked = self.keyed || self.pointing.read(cx).clicked;
        if !asked && self.scrolled_to.is_some_and(|was| was != now) {
            self.pointing.update(cx, |p, cx| p.scrolled(window, cx));
        }
        let a11y = window.is_a11y_active();
        let used = in_use(&self.table, window, cx);
        let at_it = self.pointing.read(cx).on() || a11y || used;
        // Not under an open menu: it lives in the live table.
        let menu = self.table.read(cx).delegate().holds_menu(window, cx);
        let still_able = !menu && can_be_still(self.table.read(cx), cx);
        let scrolling = still_able && !a11y && self.pointing.read(cx).scrolling();
        // A block's grid its log moves: the wheel stays the log's. A wheel
        // taken from a part of a table makes it still whatever it shows.
        let carried = self.pointing.read(cx).taken() || (still_able && !a11y && self.pointing.read(cx).carried());
        let block = matches!(self.host, Host::Block);
        self.pointing.update(cx, |p, _| p.used = block && used);
        let live = !scrolling
            && !carried
            && match self.host {
                // The large grid is a table at rest; its headers are plain.
                Host::Tab => {
                    self.table.update(cx, |t, _| t.delegate_mut().set_live(at_it));
                    true
                }
                Host::Block => at_it || !still_able || barred(self.table.read(cx), self.width, window.rem_size(), cx),
            };
        let header = match self.host {
            Host::Tab => tab_header(self.table.read(cx).delegate(), cx),
            Host::Block => crate::mounted::block_header(cx),
        };
        // The row numbers need no edge in a tab; pinned columns do.
        let edge_line = matches!(self.host, Host::Block) || self.table.read(cx).delegate().has_pins();
        let grid = if live {
            match self.host {
                Host::Tab => DataTable::new(&self.table)
                    .with_size(self.table.read(cx).delegate().row_size())
                    // The grid stripes its own rows (`render_tr`), so the
                    // space under the last row stays plain.
                    .stripe(false)
                    .bordered(false)
                    .header_row_height(header)
                    // The still picture has none: live and still must agree.
                    .scroll_bounce(false)
                    .fixed_cols_border(edge_line)
                    .accessibility_label("Query results")
                    .into_any_element(),
                Host::Block => Windowed::new(&self.table, header, &self.pointing, wheeled(self.pointing.clone())).into_any_element(),
            }
        } else {
            if let Some(width) = self.width.filter(|_| scrolling) {
                clamp_sideways(self.table.read(cx), width, window.rem_size(), cx);
            }
            let table = self.table.read(cx);
            div()
                .size_full()
                .relative()
                // The keyboard lands on it, which makes it live.
                .track_focus(&self.table.focus_handle(cx))
                .child(StillGrid::new(&self.table, header, edge_line, wake(self.pointing.clone())))
                .children(still_headers(table, header, self.width, cx))
                .when(scrolling, |this| this.children(scroll_layers(table, header, !block, cx)))
                .into_any_element()
        };
        let view = cx.entity();
        let viewport = self.table.read(cx).delegate().viewport.clone();
        // A table tab's keys: which cell the pointer is on, told by one
        // listener for the whole grid.
        let pointing_keys = (live && matches!(self.host, Host::Tab) && self.table.read(cx).delegate().follows_cells())
            .then(|| pointing_at(&self.table, header));
        // Edit mode: what is changed past the grid's edges, over it. After the
        // grid, so it reads the scroll the grid has just laid out.
        let edges = (matches!(self.host, Host::Tab) && self.table.read(cx).delegate().is_editing())
            .then(|| div().absolute().inset_0().child(Edges::new(&self.table, header)));
        let (left, right) = (self.table.clone(), self.table.clone());
        let (up, down) = (self.table.clone(), self.table.clone());
        let root = div()
            .relative()
            .size_full()
            .capture_action(move |_: &SelectPrevColumn, window, cx| into_cells(&left, true, window, cx))
            .capture_action(move |_: &SelectNextColumn, window, cx| into_cells(&right, true, window, cx))
            .capture_action(move |_: &SelectUp, window, cx| into_cells(&up, false, window, cx))
            .capture_action(move |_: &SelectDown, window, cx| into_cells(&down, false, window, cx));
        // A tab's grid alone has the panel for a whole value under it; ↵ there
        // on a grid not edited puts the keyboard into it.
        let whole = match self.host {
            Host::Tab => whole_panel::panel(&self.table, window, cx),
            Host::Block => None,
        };
        let read = self.table.clone();
        let split = SharedString::from(format!("whole-value-{}", self.table.entity_id()));
        let root = root.on_action(move |_: &jnana_ui::actions::EditCell, window, cx| {
            let taken = read.update(cx, |t, cx| !t.delegate().is_editing() && ResultsGrid::focus_whole(t, window, cx));
            if !taken {
                cx.propagate();
            }
        });
        let grid = root.child(gestures(&self.pointing)).child(grid).children(pointing_keys).children(edges).child(follow(&self.pointing)).on_prepaint(move |bounds, window, cx| {
            #[cfg(test)]
            DRAWN_AT.with(|d| d.borrow_mut().push(bounds));
            viewport.set(Some(bounds));
            ResultsGrid::settle_out_of_sight(&view.read(cx).table.clone(), bounds, window, cx);
            ResultsGrid::note_chosen(&view.read(cx).table.clone(), cx);
            let width = Some(bounds.size.width);
            // The grid is in this frame now: the keyboard may come to it.
            let table = view.read(cx).table.clone();
            if table.read(cx).delegate().awaits_keys() {
                window.defer(cx, move |window, cx| {
                    let Some(from) = table.read(cx).delegate().keys_owed().cloned() else { return };
                    // With the keyboard outside (the palette, another tab) it
                    // stays owed until it is back where it was; put elsewhere
                    // in this tab, it is owed no more.
                    let here = from.is_focused(window);
                    if here || from.contains_focused(window, cx) {
                        table.update(cx, |t, _| t.delegate_mut().take_keys_from());
                    }
                    if here {
                        table.focus_handle(cx).focus(window, cx);
                    }
                });
            }
            let again = view.update(cx, |this, cx| {
                let moved = std::mem::replace(&mut this.width, width) != width;
                // Read after the table drew: a scroll it made itself (to a
                // row asked for) is in here, so only input's is seen as one.
                this.scrolled_to = Some(scrolled_to(this.table.read(cx)));
                this.keyed = false;
                this.pointing.update(cx, |p, _| p.clicked = false);
                if live {
                    std::mem::replace(&mut this.table_width, width) != width
                } else {
                    // A scrollbar that must show makes a resting grid live.
                    moved && !scrolling && barred(this.table.read(cx), width, window.rem_size(), cx)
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
        });
        match self.host {
            Host::Tab => docked_split(split, grid).panel(whole).into_any_element(),
            Host::Block => grid.into_any_element(),
        }
    }
}
