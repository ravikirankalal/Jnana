//! A block's live table, laid out over only the part of its box that shows,
//! its rows exactly where the whole table would have them, so it costs what
//! it shows however tall the block is. The kit's table takes the wheel as soon
//! as it has rows out of its view, so a vertical wheel over such a part is
//! taken from it and handed back.
//!
//! Not here: when a grid is live and what becomes of that wheel
//! ([`super`]), the still picture (`crate::grid`), the height of the box
//! (`jnana_terminal::grid_host`, [`crate::mounted`]).

use std::rc::Rc;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::table::{DataTable, TableDelegate as _, TableState};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, DispatchPhase, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    IntoElement, LayoutId, ParentElement as _, Pixels, ScrollEvent, Style, Styled as _, Window, div, point, px, relative, size,
};

use super::pointing::Pointing;
use crate::grid::ResultsGrid;

/// What a vertical wheel over a part of a table is handed to.
pub(super) type Wheel = Rc<dyn Fn(ScrollEvent, &mut Window, &mut App)>;

pub(super) struct Windowed {
    table: Entity<TableState<ResultsGrid>>,
    header: Pixels,
    pointing: Entity<Pointing>,
    wheel: Wheel,
}

impl Windowed {
    pub(super) fn new(table: &Entity<TableState<ResultsGrid>>, header: Pixels, pointing: &Entity<Pointing>, wheel: Wheel) -> Self {
        Self { table: table.clone(), header, pointing: pointing.clone(), wheel }
    }
}

impl IntoElement for Windowed {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Windowed {
    type RequestLayoutState = ();
    /// The table, and where its wheel is taken from it if only part shows.
    type PrepaintState = (AnyElement, Option<Hitbox>);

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
        let (rows, row_size, vertical) = {
            let table = self.table.read(cx);
            let grid = table.delegate();
            (grid.rows_count(cx), grid.row_size(), table.vertical_scroll_handle.clone())
        };
        let row = row_size.table_row_height();
        // The rows that show: from the first whose place is under the top of
        // the view (so the header, over it, is out of view) to the last one.
        let seen = window.content_mask().bounds.intersect(&bounds);
        let top = bounds.top() + self.header;
        let (first, last) = if seen.size.height > px(0.) {
            let first = ((seen.top() - top) / row).floor().max(0.) as usize;
            let last = ((seen.bottom() - top) / row).ceil().max(0.) as usize;
            (first, last)
        } else {
            (0, 1)
        };
        let first = first.min(rows.saturating_sub(1));
        let last = last.max(first + 1).min(rows);
        let whole = first == 0 && last == rows;
        let shift = row * first as f32;
        let height = if whole { bounds.size.height } else { (self.header + row * (last - first) as f32).min(bounds.size.height - shift) };

        // A row the table asked to see is the log's to bring into view: here
        // it would only move the rows off their places.
        vertical.0.borrow_mut().deferred_scroll_to_item = None;
        let base = vertical.0.borrow().base_handle.clone();
        base.set_offset(point(base.offset().x, -shift));
        let table = DataTable::new(&self.table)
            .with_size(row_size)
            // The grid stripes its own rows (`render_tr`).
            .stripe(false)
            .bordered(false)
            .header_row_height(self.header)
            .scroll_bounce(false)
            // The log scrolls the rows; a bar across belongs at the block's
            // foot, not where the part that shows ends.
            .scrollbar_visible(false, last == rows)
            .accessibility_label("Result grid");
        let mut content = div().w(bounds.size.width).h(height).child(table).into_any_element();
        content.layout_as_root(size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(height)), window, cx);
        content.prepaint_at(point(bounds.left(), bounds.top() + shift), window, cx);
        // What the block's box is short of, which only the part with the last
        // row knows.
        if last == rows {
            self.table.read(cx).delegate().overflow.set((base.max_offset().y - shift).max(px(0.)));
        }
        // Everyone else reads this as the block's own: it has not scrolled.
        base.set_offset(point(base.offset().x, px(0.)));
        // Over the table, so that only what lies over the grid keeps the
        // wheel from it.
        let taken = (!whole).then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        (content, taken)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (content, taken): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Before the table paints: in the capture phase this is heard first.
        if let Some(hitbox) = taken.clone() {
            let (wheel, pointing) = (self.wheel.clone(), self.pointing.clone());
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                    return;
                }
                // A gesture that began sideways is the columns', to its end.
                let by = e.delta.pixel_delta(window.line_height());
                if pointing.read(cx).down() && (by.x != px(0.) || by.y != px(0.)) {
                    cx.stop_propagation();
                    wheel(e.clone(), window, cx);
                }
            });
        }
        content.paint(window, cx);
    }
}
