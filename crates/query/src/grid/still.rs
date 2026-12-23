//! A grid while nothing is at it, or while it scrolls: one element that paints
//! the live table's header, cells and selection from its state, with no
//! element, id or listener per row or cell, at the same places, so nothing
//! moves when the two swap. A table tab's marked headers are the library's own,
//! plain ([`still_headers`]). A wheel up or down is left to whoever is around
//! it; a press or a sideways wheel is handed on to the live grid.
//!
//! Not here: when a grid is still, and its scrollbars and wheel while it
//! scrolls (`crate::grid_view`), the live cells (`delegate`), what only edit
//! mode or an agent's marks show (such a grid is never still,
//! [`can_be_still`]).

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

/// Whether the grid in `table` shows nothing that only the live table draws.
pub(crate) fn can_be_still(table: &TableState<ResultsGrid>, cx: &App) -> bool {
    let grid = table.delegate();
    grid.edit.is_none()
        && grid.editor.is_none()
        && grid.marked.is_empty()
        && grid.agent_cells.is_empty()
        && grid.header_menu.is_none()
        && (!grid.empty_state_shown() || grid.rows_count(cx) > 0)
}

/// The columns and the space after them, when they are wider than `width`: by
/// how much.
fn overflow(table: &TableState<ResultsGrid>, width: Pixels, rem: Pixels, cx: &App) -> Pixels {
    (widths(table, cx).into_iter().sum::<Pixels>() + rems(LAST_EMPTY_COL).to_pixels(rem) - width).max(px(0.))
}

/// Whether a grid `width` wide has a scrollbar that always shows: at rest
/// that is the live table's.
pub(crate) fn barred(table: &TableState<ResultsGrid>, width: Option<Pixels>, rem: Pixels, cx: &App) -> bool {
    cx.theme().scrollbar_mode == ScrollbarMode::Always && width.is_some_and(|width| overflow(table, width, rem, cx) > px(0.))
}

/// Keeps a still grid's sideways offset within its columns, as the live table
/// does when it draws.
pub(crate) fn clamp_sideways(table: &TableState<ResultsGrid>, width: Pixels, rem: Pixels, cx: &App) {
    let offset = table.horizontal_scroll_handle.offset();
    let x = offset.x.clamp(-overflow(table, width, rem, cx), px(0.));
    if x != offset.x {
        table.horizontal_scroll_handle.set_offset(point(x, offset.y));
    }
}

/// How many table columns stay at the left: the leading ones and the pinned.
fn fixed_count(grid: &ResultsGrid, columns: usize) -> usize {
    (grid.lead() + grid.view.iter().take_while(|c| grid.is_pinned(**c)).count()).min(columns)
}

/// The width of the columns that stay at the left.
pub(crate) fn fixed_width(table: &TableState<ResultsGrid>, cx: &App) -> Pixels {
    let widths = widths(table, cx);
    let fixed = fixed_count(table.delegate(), widths.len());
    widths[..fixed].iter().copied().sum()
}

/// A table tab's headers over its still grid: the library's own, plain, at the
/// columns in view. `None` for a grid without header marks.
pub(crate) fn still_headers(table: &TableState<ResultsGrid>, header: Pixels, width: Option<Pixels>, cx: &App) -> Option<gpui_kit::AnyElement> {
    let grid = table.delegate();
    grid.header_marks()?;
    let widths = widths(table, cx);
    let fixed = fixed_count(grid, widths.len());
    let edge: Pixels = widths[..fixed].iter().copied().sum();
    let offset_x = table.horizontal_scroll_handle.offset().x;
    let (mut held, mut moving) = (Vec::new(), Vec::new());
    let mut x = px(0.);
    for (i, w) in widths.iter().copied().enumerate() {
        let (at, group, from) = if i < fixed { (x, &mut held, px(0.)) } else { (x + offset_x - edge, &mut moving, edge) };
        x += w;
        let Some(c) = grid.data_col(i) else { continue };
        if at + w > px(0.) && width.is_none_or(|width| at < width - from) {
            group.push(div().absolute().top_0().left(at).w(w).h(header - px(1.)).child(grid.plain_header(c)));
        }
    }
    let clip = || div().absolute().top_0().h(header).overflow_hidden();
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(header)
            .child(clip().left_0().w(edge).children(held))
            .child(clip().left(edge).right_0().children(moving))
            .into_any_element(),
    )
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

    /// `text` shaped, whole: for what the live table never cuts.
    fn whole(&self, text: SharedString, window: &Window, cx: &App) -> ShapedLine {
        self.shape(text, px(f32::MAX), window, cx)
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
/// the live table and its delegate draw it; `edge_line` draws the line after
/// the columns that stay at the left.
fn lay(table: &TableState<ResultsGrid>, header: Pixels, edge_line: bool, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Scene {
    let grid = table.delegate();
    let theme = cx.theme();
    let rem = window.rem_size();
    let base = window.text_style();
    let pad = grid.row_size().table_cell_padding();
    let row_height = grid.row_size().table_row_height();
    let widths = widths(table, cx);
    let fixed = fixed_count(grid, widths.len());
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
                let line = muted.whole("#".into(), window, cx);
                said = "#".into();
                let y = top + (inner - muted.line) / 2.;
                scene.text(clip, line.clone(), point(start + width - line.width(), y), muted.line);
            }
            // A table tab's: the elements [`still_headers`] lays over.
            Some(c) if grid.header_marks().is_some() => {
                said = grid.columns[c].name.clone().into();
                // The resize handle's hairline.
                scene.quad(clip, rect(at + w - px(1.), top, px(1.), inner), theme.table_row_border);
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
    let edge_line = edge_line && fixed > 0;
    if edge_line {
        scene.quad(bounds, rect(edge - px(1.), top, px(1.), header), theme.border);
    }
    let (picked_cell, clicked_cell) = (table.selected_cell(), table.right_clicked_cell());
    let (picked_row, clicked_row) = (table.selected_row(), table.right_clicked_row());
    let row_bg = if theme.list.active_highlight { theme.tokens.table_active } else { theme.tokens.accent };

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
        let selected = picked_row == Some(r);
        let bordered = selected || r + 1 < rows || !filled;
        let height = if bordered { row_height - px(1.) } else { row_height };
        if selected {
            scene.quad(body, rect(left, y, bounds.size.width, height), row_bg);
        }
        // Over the row's own background, as `render_tr` lays it.
        if grid.is_picked(r) {
            scene.quad(body, rect(left, y, bounds.size.width, height), theme.table_active);
        } else if r % 2 == 1 {
            scene.quad(body, rect(left, y, bounds.size.width, height), theme.table_even);
        }
        for &(i, at, w, from) in &columns {
            let clip = rect(from, y, (at + w).min(right) - from, height).intersect(&body);
            let (start, width) = (at + pad.left, w - pad.left - pad.right);
            let middle = |line: Pixels| y + pad.top + (height - pad.top - pad.bottom - line) / 2.;
            // As the live cell: a value is cut to its column; a row number
            // and NULL run whole into its padding.
            let mut cut = false;
            let (words, look, at_right): (SharedString, Face, bool) = match grid.data_col(i) {
                None => ((r + 1).to_string().into(), Face { font: number.font.clone(), ..number }, true),
                Some(c) => {
                    let kind = grid.columns[c].kind;
                    let (family, size) = if grid.mono(kind) { (mono.clone(), compact) } else { (base.font_family.clone(), text_size) };
                    let at_right = grid.right_aligned(kind);
                    match grid.value(r, c) {
                        None => ("NULL".into(), Face::new(&base, family, size, theme.muted_foreground, rem).italic(), at_right),
                        Some(v) => {
                            cut = true;
                            let text: SharedString = match display_text(v, DISPLAY_CHARS) {
                                Some(short) => short.into(),
                                None => SharedString::from(v.to_string()),
                            };
                            (text, Face::new(&base, family, size, base.color, rem), at_right)
                        }
                    }
                }
            };
            let cell = rect(at, y, w, height);
            // A find match tints its whole cell, under the words.
            if let (Some(find), Some(c), Some(data_row)) = (&grid.find, grid.data_col(i), grid.order.get(r).copied())
                && find.is_hit(data_row, c)
            {
                let current = find.current() == Some((data_row, c));
                scene.quad(clip, cell, theme.warning.opacity(if current { 0.5 } else { 0.24 }));
            }
            let line = if cut { look.shape(words.clone(), width, window, cx) } else { look.whole(words.clone(), window, cx) };
            // A number as it is painted, so that a test sees one cut short.
            record(|| {
                let painted = if at_right { line.text.to_string() } else { words.to_string() };
                (format!("table-cell{}{r}:{i}", if i < fixed { ":" } else { "-" }), cell, painted)
            });
            let text_x = if at_right { start + width - line.width() } else { start };
            // NULL is clipped inside the padding, a row number at the column.
            let within = match grid.data_col(i) {
                Some(_) if !cut => clip.intersect(&rect(start, y, width, height)),
                _ => clip,
            };
            scene.text(within, line, point(text_x, middle(look.line)), look.line);
            // The selected cell, and the one a menu was opened on, over them.
            if picked_cell == Some((r, i)) {
                let ring = fill(cell, theme.tokens.table_active).border_widths(px(1.)).border_color(theme.table_active_border);
                scene.0.push((clip, Draw::Quad(ring)));
            } else if clicked_cell == Some((r, i)) {
                let ring = fill(cell, gpui_kit::transparent_black()).border_widths(px(1.)).border_color(theme.table_active_border.opacity(0.5));
                scene.0.push((clip, Draw::Quad(ring)));
            }
        }
        if edge_line {
            scene.quad(body, rect(edge - px(1.), y, px(1.), height), theme.border);
        }
        if bordered && clicked_row != Some(r) {
            scene.quad(body, rect(left, y + height, bounds.size.width, px(1.)), theme.table_row_border);
        }
        if clicked_row == Some(r) {
            let top = if r == 0 { y } else { y - px(1.) };
            let ring = fill(rect(left, top, bounds.size.width, y + row_height - top), gpui_kit::transparent_black())
                .border_widths(px(1.))
                .border_color(theme.selection);
            scene.0.push((body, Draw::Quad(ring)));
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

/// The still grid, filling its box.
pub(crate) struct StillGrid {
    table: Entity<TableState<ResultsGrid>>,
    header: Pixels,
    /// Whether the columns that stay at the left have a line after them.
    edge_line: bool,
    wake: Wake,
}

impl StillGrid {
    pub(crate) fn new(table: &Entity<TableState<ResultsGrid>>, header: Pixels, edge_line: bool, wake: Wake) -> Self {
        Self { table: table.clone(), header, edge_line, wake }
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
        (hitbox, lay(self.table.read(cx), self.header, self.edge_line, bounds, window, cx))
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
        // In the capture phase: a scrollbar over it must not take the press,
        // the live grid's takes it.
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered(window) {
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
                // It keeps the wheel from what is around, or leaves it.
                wake(PlatformInput::Scroll(e.clone()), Default::default(), window, cx);
            }
        });
    }
}
