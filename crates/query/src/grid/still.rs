//! A block's grid while nothing is at it: one element that paints the live
//! table's header and cells from its state, with no element, id or listener
//! per cell, at the same places, so nothing moves when the two swap. A wheel
//! up or down passes to the log; a press or a sideways wheel is handed on to
//! the live grid.
//!
//! Not here: when a grid is live (`crate::grid_view`), the live cells
//! (`delegate`), what only a table tab, find or edit mode shows (such a grid
//! is never still, [`can_be_still`]).

use std::cell::Cell;

use gpui_kit::assets::IconNamed as _;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::{
    Bounds, ContentMask, DispatchPhase, Element, ElementId, Font, FontStyle, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    MouseUpEvent, PaintQuad, PlatformInput, Point, ScrollEvent, ShapedLine, Style, TextAlign, TextStyle, TransformationMatrix, TruncateFrom, fill, point,
    relative, size,
};

use super::*;

/// What the still grid hands on: the press or wheel, and the release if one
/// comes before the live grid is drawn.
pub(crate) type Wake = Rc<dyn Fn(PlatformInput, Rc<Cell<Option<MouseUpEvent>>>, &mut Window, &mut App)>;

/// The kit's table puts this much empty space after the last column.
const LAST_EMPTY_COL: f32 = 0.75;

#[cfg(test)]
thread_local! {
    static PAINTED: std::cell::RefCell<Vec<(String, Bounds<Pixels>, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The cells and headers still grids laid out since this was last asked: the
/// live table's id for each, its place, and its words.
#[cfg(test)]
pub(crate) fn take_painted() -> Vec<(String, Bounds<Pixels>, String)> {
    PAINTED.with(std::cell::RefCell::take)
}

/// Whether the grid in `table`, last drawn `width` wide, shows nothing at
/// rest that only the live table draws.
pub(crate) fn can_be_still(table: &TableState<ResultsGrid>, width: Option<Pixels>, rem: Pixels, cx: &App) -> bool {
    let grid = table.delegate();
    let plain = grid.marks.is_none()
        && grid.edit.is_none()
        && grid.editor.is_none()
        && grid.find.is_none()
        && grid.marked.is_empty()
        && grid.agent_cells.is_empty()
        && grid.header_menu.is_none()
        && !grid.has_picked_rows()
        && (!grid.empty_state_shown() || grid.rows_count(cx) > 0);
    // A scrollbar that always shows is the live table's.
    let barred = cx.theme().scrollbar_mode == ScrollbarMode::Always && width.is_some_and(|width| widths(table, cx).into_iter().sum::<Pixels>() + rems(LAST_EMPTY_COL).to_pixels(rem) > width);
    plain && !barred
}

/// Each table column's width, as the live table lays them out.
fn widths(table: &TableState<ResultsGrid>, cx: &App) -> Vec<Pixels> {
    let grid = table.delegate();
    (0..grid.columns_count(cx)).map(|i| table.col_width(i).unwrap_or_else(|| grid.column(i, cx).width)).collect()
}

struct Face {
    font: Font,
    size: Pixels,
    line: Pixels,
    color: Hsla,
}

impl Face {
    fn new(base: &TextStyle, family: SharedString, size: Pixels, color: Hsla, rem: Pixels) -> Self {
        let mut font = base.font();
        font.family = family;
        let mut style = base.clone();
        style.font_size = size.into();
        Self { font, size, line: style.line_height_in_pixels(rem), color }
    }

    fn bold(mut self) -> Self {
        self.font.weight = FontWeight::SEMIBOLD;
        self
    }

    fn italic(mut self) -> Self {
        self.font.style = FontStyle::Italic;
        self
    }

    /// `text` shaped, cut with "…" when it is wider than `max`.
    fn shape(&self, text: SharedString, max: Pixels, window: &Window, cx: &App) -> ShapedLine {
        let run = TextRun { len: text.len(), font: self.font.clone(), color: self.color, ..Default::default() };
        let line = window.text_system().shape_line(text.clone(), self.size, std::slice::from_ref(&run), None);
        if line.width() <= max {
            return line;
        }
        let mut wrapper = cx.text_system().line_wrapper(self.font.clone(), self.size);
        let (short, runs) = wrapper.truncate_line(text, max, "…", std::slice::from_ref(&run), TruncateFrom::End);
        window.text_system().shape_line(short, self.size, &runs, None)
    }
}

pub(crate) enum Draw {
    Quad(PaintQuad),
    Text { line: ShapedLine, at: Point<Pixels>, height: Pixels },
    Icon { path: SharedString, at: Bounds<Pixels>, color: Hsla },
}

/// What to paint, each with the box it is clipped to.
#[derive(Default)]
pub(crate) struct Scene(Vec<(Bounds<Pixels>, Draw)>);

impl Scene {
    fn quad(&mut self, clip: Bounds<Pixels>, at: Bounds<Pixels>, color: impl Into<gpui_kit::Background>) {
        self.0.push((clip, Draw::Quad(fill(at, color))));
    }

    fn text(&mut self, clip: Bounds<Pixels>, line: ShapedLine, at: Point<Pixels>, height: Pixels) {
        self.0.push((clip, Draw::Text { line, at, height }));
    }
}

fn rect(x: Pixels, y: Pixels, w: Pixels, h: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(w, h))
}

/// Lays out the grid in `table` over `bounds`, its header `header` tall, as
/// the live table and its delegate draw it.
fn lay(table: &TableState<ResultsGrid>, header: Pixels, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Scene {
    let grid = table.delegate();
    let theme = cx.theme();
    let rem = window.rem_size();
    let base = window.text_style();
    let pad = grid.row_size().table_cell_padding();
    let row_height = grid.row_size().table_row_height();
    let widths = widths(table, cx);
    let lead = grid.lead();
    let fixed = (lead + grid.view.iter().take_while(|c| grid.is_pinned(**c)).count()).min(widths.len());
    let (left, top, right) = (bounds.left(), bounds.top(), bounds.right());
    let offset_x = table.horizontal_scroll_handle.offset().x;
    let offset_y = table.vertical_scroll_handle.0.borrow().base_handle.offset().y;
    // Where the columns that scroll are cut off: after the fixed ones.
    let edge = left + widths[..fixed].iter().copied().sum::<Pixels>();
    let mut x = left;
    // (table column, its left edge, its width, the left edge of its clip).
    let mut columns = Vec::new();
    for (i, w) in widths.iter().copied().enumerate() {
        let (at, from) = if i < fixed { (x, left) } else { (x + offset_x, edge) };
        if at + w > from && at < right {
            columns.push((i, at, w, at.max(from)));
        }
        x += w;
    }

    let text_size = rems(if grid.row_size() == COMPACT_ROW { 0.75 } else { 0.875 }).to_pixels(rem);
    let small = rems(0.75).to_pixels(rem);
    let compact = rems(COMPACT_TEXT).to_pixels(rem);
    let mono = theme.mono_font_family.clone();
    let number = Face::new(&base, mono.clone(), small, theme.muted_foreground, rem);
    let show_types = jnana_ui::AppPrefs::global(cx).is_show_column_types();

    let mut scene = Scene::default();
    scene.quad(bounds, bounds, theme.tokens.table);
    scene.quad(bounds, rect(left, top, bounds.size.width, header), theme.tokens.table_head);

    let inner = header - px(1.);
    for &(i, at, w, from) in &columns {
        let cell = rect(at, top, w, inner);
        let clip = rect(from, top, (at + w).min(right) - from, inner);
        let (start, width) = (at + pad.left, w - pad.left - pad.right);
        let said: SharedString;
        match grid.data_col(i) {
            None => {
                let muted = Face::new(&base, base.font_family.clone(), small, theme.muted_foreground, rem);
                let line = muted.shape("#".into(), width, window, cx);
                said = "#".into();
                let y = top + (inner - muted.line) / 2.;
                scene.text(clip, line.clone(), point(start + width - line.width(), y), muted.line);
            }
            Some(c) => {
                let column = &grid.columns[c];
                let at_right = column.kind.right_aligned();
                let sorted = grid.sort_of(c);
                let color = if sorted.is_some() { theme.primary } else { theme.table_head_foreground };
                let name = Face::new(&base, base.font_family.clone(), compact, color, rem).bold();
                let kind = Face::new(&base, mono.clone(), small, theme.muted_foreground, rem);
                // The ⌄ button lies over the name's row and takes no room.
                let (gap, icon) = (rems(0.25).to_pixels(rem), rems(0.75).to_pixels(rem));
                let name_row = name.line;
                let total = name_row + if show_types { kind.line } else { px(0.) };
                let y = top + (inner - total) / 2.;
                let mut marks: Vec<(SharedString, Hsla)> = Vec::new();
                if let Some(descending) = sorted {
                    let arrow = if descending { IconName::ArrowDown } else { IconName::ArrowUp };
                    marks.push((arrow.path(), theme.primary));
                }
                if grid.is_pinned(c) {
                    marks.push((AppIcon::Pin.path(), theme.muted_foreground));
                }
                let marks_width = (icon + gap) * marks.len() as f32;
                said = column.name.clone().into();
                let line = name.shape(column.name.replace('\n', " ").into(), width - marks_width, window, cx);
                let name_width = line.width().ceil().min(width - marks_width);
                // The marks on the name's inner side: a right-aligned name
                // stays on its values' right edge.
                let (name_x, mut mark_x) =
                    if at_right { (start + width - line.width(), start + width - name_width - marks_width) } else { (start, start + name_width + gap) };
                record(|| (format!("column-name:{c}"), rect(name_x, y, line.width(), name.line), column.name.clone()));
                scene.text(clip, line, point(name_x, y), name.line);
                for (path, color) in marks {
                    scene.0.push((clip, Draw::Icon { path, at: rect(mark_x, y + (name_row - icon) / 2., icon, icon), color }));
                    mark_x += icon + gap;
                }
                if show_types {
                    let line = kind.shape(column.type_name.to_ascii_lowercase().into(), width, window, cx);
                    let type_x = if at_right { start + width - line.width() } else { start };
                    scene.text(clip, line, point(type_x, y + name_row), kind.line);
                }
                // The resize handle's hairline.
                scene.quad(clip, rect(at + w - px(1.), top, px(1.), inner), theme.table_row_border);
            }
        }
        record(|| (format!("col-header:{i}"), cell, said.to_string()));
    }
    scene.quad(bounds, rect(left, top + inner, bounds.size.width, px(1.)), theme.border);
    if fixed > 0 {
        scene.quad(bounds, rect(edge - px(1.), top, px(1.), header), theme.border);
    }

    let rows = grid.rows_count(cx);
    let body = rect(left, top + header, bounds.size.width, (bounds.size.height - header).max(px(0.)));
    let filled = body.size.height > px(0.) && body.size.height <= row_height * rows as f32;
    // Only the rows the window shows: a block's box can be far taller.
    let seen = window.content_mask().bounds.intersect(&bounds);
    let above = seen.top().max(top + header) - (top + header + offset_y);
    let first = (above / row_height).floor().max(0.) as usize;
    for r in first..rows {
        let y = top + header + offset_y + row_height * r as f32;
        if y >= seen.bottom() {
            break;
        }
        let bordered = r + 1 < rows || !filled;
        let height = if bordered { row_height - px(1.) } else { row_height };
        if r % 2 == 1 {
            scene.quad(body, rect(left, y, bounds.size.width, height), theme.table_even);
        }
        for &(i, at, w, from) in &columns {
            let clip = rect(from, y, (at + w).min(right) - from, height).intersect(&body);
            let (start, width) = (at + pad.left, w - pad.left - pad.right);
            let middle = |line: Pixels| y + pad.top + (height - pad.top - pad.bottom - line) / 2.;
            let (words, look, at_right): (SharedString, Face, bool) = match grid.data_col(i) {
                None => ((r + 1).to_string().into(), Face { font: number.font.clone(), ..number }, true),
                Some(c) => {
                    let kind = grid.columns[c].kind;
                    let (family, size) = if grid.mono(kind) { (mono.clone(), compact) } else { (base.font_family.clone(), text_size) };
                    let at_right = grid.right_aligned(kind);
                    match grid.value(r, c) {
                        None => ("NULL".into(), Face::new(&base, family, size, theme.muted_foreground, rem).italic(), at_right),
                        Some(v) => {
                            let text: SharedString = match display_text(v, DISPLAY_CHARS) {
                                Some(short) => short.into(),
                                None => SharedString::from(v.to_string()),
                            };
                            (text, Face::new(&base, family, size, base.color, rem), at_right)
                        }
                    }
                }
            };
            record(|| (format!("table-cell{}{r}:{i}", if i < fixed { ":" } else { "-" }), rect(at, y, w, height), words.to_string()));
            let line = look.shape(words, width, window, cx);
            let text_x = if at_right { start + width - line.width() } else { start };
            scene.text(clip, line, point(text_x, middle(look.line)), look.line);
        }
        if fixed > 0 {
            scene.quad(body, rect(edge - px(1.), y, px(1.), height), theme.border);
        }
        if bordered {
            scene.quad(body, rect(left, y + height, bounds.size.width, px(1.)), theme.table_row_border);
        }
    }
    scene
}

#[cfg(test)]
fn record(cell: impl FnOnce() -> (String, Bounds<Pixels>, String)) {
    PAINTED.with(|p| p.borrow_mut().push(cell()));
}

#[cfg(not(test))]
fn record(_: impl FnOnce() -> (String, Bounds<Pixels>, String)) {}

/// The still grid, filling its block's box.
pub(crate) struct StillGrid {
    table: Entity<TableState<ResultsGrid>>,
    header: Pixels,
    wake: Wake,
}

impl StillGrid {
    pub(crate) fn new(table: &Entity<TableState<ResultsGrid>>, header: Pixels, wake: Wake) -> Self {
        Self { table: table.clone(), header, wake }
    }
}

impl Element for StillGrid {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Scene);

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
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        (hitbox, lay(self.table.read(cx), self.header, bounds, window, cx))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (hitbox, scene): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (clip, draw) in scene.0.drain(..) {
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| match draw {
                Draw::Quad(quad) => window.paint_quad(quad),
                Draw::Text { line, at, height } => {
                    _ = line.paint(at, height, TextAlign::Left, None, window, cx);
                }
                Draw::Icon { path, at, color } => {
                    _ = window.paint_svg(at, path, None, TransformationMatrix::unit(), color, cx);
                }
            });
        }
        // A press is handed to the live grid, with its release if that comes
        // before the live grid is drawn.
        let pressed = Rc::new(Cell::new(false));
        let released = Rc::new(Cell::new(None::<MouseUpEvent>));
        let (hitbox, wake) = (hitbox.clone(), self.wake.clone());
        let (down, held) = (pressed.clone(), released.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                down.set(true);
                cx.stop_propagation();
                wake(PlatformInput::MouseDown(e.clone()), held.clone(), window, cx);
            }
        });
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, _| {
            if phase == DispatchPhase::Capture && pressed.get() {
                released.set(Some(e.clone()));
            }
        });
        // A sideways wheel over columns that reach past the box.
        let table = self.table.read(cx);
        let wide = widths(table, cx).into_iter().sum::<Pixels>() > bounds.size.width;
        let wake = self.wake.clone();
        let seen = window.content_mask().bounds.intersect(&bounds);
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            let delta = e.delta.pixel_delta(window.line_height());
            if phase == DispatchPhase::Bubble && wide && seen.contains(&e.position) && delta.x.abs() > delta.y.abs() {
                cx.stop_propagation();
                wake(PlatformInput::Scroll(e.clone()), Default::default(), window, cx);
            }
        });
    }
}
