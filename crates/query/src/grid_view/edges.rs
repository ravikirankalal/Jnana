//! What waits past the edges of a grid being edited (boards `edit-edges` and
//! `edge-sides`): the library's `EdgeJumps` laid over the rows alone, clear of
//! the header, the pinned columns and the scrollbars, counting the changed
//! rows out of view as the grid is scrolled, and going to the nearest. The
//! changed columns out of view to the sides are counted here too and left on
//! the grid for the line under the rows.
//!
//! An element of its own so that it reads the table after the table has laid
//! itself out in the same frame: the counts on the edges never trail a scroll
//! (the line under the rows follows a frame later).
//!
//! Not here: where the changes stand (`crate::grid`'s places), the buttons
//! and ticks (`jnana_ui::system`), the line under the rows
//! (`crate::table_query`).

use std::collections::BTreeMap;

use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::table::TableState;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement as _,
    Pixels, Style, Styled as _, Window, div, point, px, relative, rems, size,
};
use jnana_ui::system::{Edge, EdgeJumps};

use crate::grid::{Kinds, Places, ResultsGrid, Sides, Spot, column_widths, fixed_width};

/// A data row, and the data column to select in it.
type Target = Option<(usize, Option<usize>)>;

/// Below this the line under the rows takes the short words (board
/// `edge-sides`, "Narrow"): "Add row" and both buttons in words need it.
const WORDS_WIDTH: f32 = 32.;

/// What is out of view, and where each edge's button goes.
struct Beyond {
    places: std::rc::Rc<Places>,
    above: Kinds,
    below: Kinds,
    sides: Sides,
    /// The targets above and below.
    targets: [Target; 2],
    /// Whether there are rows to scroll to, so a place to put ticks.
    scrolls: bool,
    /// Where the buttons go, inside the grid's box: clear of what stays put;
    /// `None` where nothing is left of it.
    over: Option<Bounds<Pixels>>,
}

impl Beyond {
    /// What is past the edges of the grid in `table`, drawn in `bounds` under
    /// a header `header` tall; `None` with no change to point at.
    fn of(table: &TableState<ResultsGrid>, header: Pixels, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Option<Self> {
        let grid = table.delegate();
        let places = grid.places();
        if places.is_empty() {
            return None;
        }
        // Half a pixel of rounding is still in view.
        let slack = px(0.5);
        let row_height = grid.row_size().table_row_height();
        let body = (bounds.size.height - header).max(px(0.));
        let scrolled = -table.vertical_scroll_handle.0.borrow().base_handle.offset().y;
        let rows = grid.row_count();
        // The rows wholly in view.
        let first = ((scrolled - slack) / row_height).ceil().max(0.) as usize;
        let end = (((scrolled + body + slack) / row_height).floor().max(0.) as usize).min(rows).max(first);

        let widths = column_widths(table, cx);
        let edge = fixed_width(table, cx);
        let offset = table.horizontal_scroll_handle.offset().x;
        let room = table.horizontal_scroll_handle.bounds().size.width;
        let view_end = match room > px(0.) && edge + room < bounds.size.width {
            true => edge + room,
            false => bounds.size.width,
        };
        // Changed columns out of view: by table column, the first row in view
        // that changed it.
        let (mut left, mut right) = (BTreeMap::new(), BTreeMap::new());
        for spot in places.within(first..end) {
            for &col in &spot.cols {
                let Some(t) = grid.table_col(col) else { continue };
                if grid.is_pinned(col) {
                    continue;
                }
                let Some(&width) = widths.get(t) else { continue };
                let from = widths.iter().take(t).copied().sum::<Pixels>() + offset;
                let to = from + width;
                // One wider than the view, and covering it, is in view.
                if from < edge - slack && to <= view_end + slack {
                    left.entry(t).or_insert((spot.row, Some(col)));
                } else if to > view_end + slack && from >= edge - slack {
                    right.entry(t).or_insert((spot.row, Some(col)));
                }
            }
        }
        let row_target = |spot: &Spot| (spot.row, grid.first_shown(spot));
        let targets = [places.last_before(first).map(row_target), places.first_from(end).map(row_target)];
        let sides = Sides {
            left: left.len(),
            right: right.len(),
            to_left: left.values().next_back().copied(),
            to_right: right.values().next().copied(),
            narrow: bounds.size.width < rems(WORDS_WIDTH).to_pixels(window.rem_size()),
        };

        // Over the rows alone.
        let scrolls = row_height * rows as f32 > body + slack;
        let wide = widths.iter().copied().sum::<Pixels>() > bounds.size.width + slack;
        let right_end = bounds.size.width - if scrolls { Scrollbar::width() } else { px(0.) };
        let bottom = bounds.size.height - if wide { Scrollbar::width() } else { px(0.) };
        // Pinned columns that leave no room: the buttons lie over them rather
        // than not at all.
        let start = if right_end - edge < rems(8.).to_pixels(window.rem_size()) { px(0.) } else { edge };
        let over = Bounds::new(point(start, header), size(right_end - start, bottom - header));
        let over = (over.size.width > px(0.) && over.size.height > px(0.)).then_some(over);
        let (above, below) = (places.before(first), places.from(end));
        Some(Self { places, above, below, sides, targets, scrolls, over })
    }
}

/// The element over a tab's grid in edit mode; fills its parent.
pub(super) struct Edges {
    table: Entity<TableState<ResultsGrid>>,
    header: Pixels,
}

impl Edges {
    pub(super) fn new(table: &Entity<TableState<ResultsGrid>>, header: Pixels) -> Self {
        Self { table: table.clone(), header }
    }
}

impl Element for Edges {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size = size(relative(1.).into(), relative(1.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let beyond = Beyond::of(self.table.read(cx), self.header, bounds, window, cx);
        // For the line under the rows, which is drawn outside this grid: told
        // of a change once the frame is done.
        let sides = beyond.as_ref().map_or_else(Sides::default, |b| b.sides);
        if self.table.read(cx).delegate().sides() != sides {
            self.table.update(cx, |t, _| t.delegate_mut().set_sides(sides));
            let table = self.table.clone();
            cx.defer(move |cx| table.update(cx, |_, cx| cx.notify()));
        }
        let beyond = beyond?;
        let over = beyond.over?;
        let (above, below, targets) = (beyond.above, beyond.below, beyond.targets);
        let table = self.table.clone();
        let mut jumps = EdgeJumps::new("edit-edges")
            .above(above.0, above.1, above.2)
            .below(below.0, below.1, below.2)
            .on_go(move |edge, window, cx| {
                let target = match edge {
                    Edge::Above => targets[0],
                    Edge::Below => targets[1],
                    // The sides are the line's under the rows.
                    Edge::Left | Edge::Right => None,
                };
                let Some((row, col)) = target else { return };
                table.update(cx, |t, cx| ResultsGrid::jump_to(t, row, col, window, cx));
            });
        if beyond.scrolls {
            jumps = jumps.track_of(beyond.places.track.clone());
        }
        let mut element = div().relative().w(over.size.width).h(over.size.height).child(jumps).into_any_element();
        element.layout_as_root(size(AvailableSpace::Definite(over.size.width), AvailableSpace::Definite(over.size.height)), window, cx);
        element.prepaint_at(bounds.origin + over.origin, window, cx);
        Some(element)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        element: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(element) = element {
            element.paint(window, cx);
        }
    }
}
