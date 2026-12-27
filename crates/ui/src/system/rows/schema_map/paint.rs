//! Drawing a `SchemaMap`'s plan in three passes: what hangs under the grid's
//! plane; the plane itself, a thin wash with the grid and the lines on it, so
//! that the lower halves are seen through it; what stands over the plane, from
//! the far blocks to the near ones. A layer the plane cuts has its words drawn
//! last, whole.
//!
//! Colours come from the theme: three shades of a face are the background
//! with a little ink over it, more or less by the way the face is turned.
//!
//! Not here: where anything stands (`plan`), how letters follow a slope
//! (`lettering`), what a click or the wheel does (`schema_map`).

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    App, Bounds, ContentMask, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, TruncateFrom, Window, fill, font,
    point, px, size,
};

use super::Side;
use super::lettering::Letters;
use super::plan::{Block, Kind, LEAN, Layer, Line, Plan, TILE, Tile, flat};

/// What stands out in a frame, and how words are set.
#[derive(Clone, Copy, Default)]
pub(super) struct Marked {
    pub chosen: Option<(Side, usize)>,
    pub pointed: Option<(Side, Option<usize>)>,
    /// The wheel scrolls the columns: the pointer or the keyboard is on them.
    pub hot: bool,
    /// Where the columns in sight begin and end, as shares of all of them.
    pub thumb: Option<(f32, f32)>,
    /// Words on the side faces are level instead of following the face.
    pub level: bool,
}

struct Ink {
    ground: Hsla,
    grid: Hsla,
    top: Hsla,
    left: Hsla,
    right: Hsla,
    edge: Hsla,
    layer: Hsla,
    text: Hsla,
    quiet: Hsla,
    muted: Hsla,
    accent: Hsla,
}

impl Ink {
    fn new(theme: &Theme) -> Self {
        let over = |strength: f32| theme.background.blend(theme.foreground.opacity(strength));
        // Light from above and the left: in the dark theme more ink is
        // lighter, in the light one darker.
        let (top, left, right) = if theme.is_dark() { (0.20, 0.12, 0.06) } else { (0.02, 0.06, 0.12) };
        Self {
            ground: theme.background,
            grid: theme.border.opacity(0.55),
            top: over(top),
            left: over(left),
            right: over(right),
            edge: over(0.40),
            layer: over(0.20),
            text: theme.foreground,
            // Types: a step under the names, and still clear through the plane.
            quiet: theme.foreground.opacity(0.8),
            muted: theme.muted_foreground,
            accent: theme.primary,
        }
    }
}

/// The part of the blocks a pass draws.
#[derive(Clone, Copy, PartialEq)]
enum Half {
    Under,
    Over,
}

struct Set<'a> {
    font: &'a Font,
    size: f32,
    color: Hsla,
}

/// The faces words are set in.
struct Fonts {
    names: Letters,
    types: Letters,
    title: Font,
    plain: Font,
}

struct Pen<'a> {
    origin: Point<Pixels>,
    scale: f32,
    window: &'a mut Window,
}

impl Pen<'_> {
    fn at(&self, tile: Tile, up: f32) -> Point<Pixels> {
        let (x, y) = flat(tile);
        self.place(x, y - up)
    }

    fn place(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.origin.x + px(x * self.scale), self.origin.y + px(y * self.scale))
    }

    fn face(&mut self, corners: &[Point<Pixels>], color: Hsla) {
        let mut path = PathBuilder::fill();
        path.add_polygon(corners, true);
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    fn strokes(&mut self, runs: &[Vec<Point<Pixels>>], width: f32, color: Hsla) {
        let mut path = PathBuilder::stroke(px(width));
        for run in runs.iter().filter(|run| run.len() > 1) {
            path.add_polygon(run, false);
        }
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    /// `text` on one line, cut with "…" where it is wider than `room`.
    fn shaped(&self, text: &SharedString, set: &Set, room: f32, cx: &App) -> ShapedLine {
        let (size, max) = (px(set.size * self.scale), px(room.max(0.) * self.scale));
        let run = TextRun { len: text.len(), font: set.font.clone(), color: set.color, ..Default::default() };
        let line = self.window.text_system().shape_line(text.clone(), size, std::slice::from_ref(&run), None);
        if line.width() <= max {
            return line;
        }
        let mut wrapper = cx.text_system().line_wrapper(set.font.clone(), size);
        let (short, runs) = wrapper.truncate_line(text.clone(), max, "…", std::slice::from_ref(&run), TruncateFrom::End);
        self.window.text_system().shape_line(short, size, &runs, None)
    }

    /// Level words, their middle at `(x, y)`.
    fn centred(&mut self, text: &SharedString, set: &Set, (x, y): (f32, f32), room: f32, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        let line = self.shaped(text, set, room, cx);
        let (wide, tall) = (f32::from(line.width()) / self.scale, 18.);
        let at = self.place(x - wide / 2., y - tall / 2.);
        _ = line.paint(at, px(tall * self.scale), TextAlign::Left, None, self.window, cx);
    }

    /// Words along a face: `(x, y)` is the middle of the line's left end, and
    /// the line goes down by `lean` for each pixel to the right.
    #[allow(clippy::too_many_arguments)]
    fn sloping(&mut self, text: &SharedString, letters: &Letters, size: f32, color: Hsla, (x, y): (f32, f32), lean: f32, room: f32, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        let line = self.shaped(text, &Set { font: &letters.font, size, color }, room, cx);
        // Where a level line of its own height would put the baseline.
        let down = (f32::from(line.ascent) - f32::from(line.descent)) / 2.;
        let mut start = self.place(x, y);
        start.y += px(down);
        letters.paint_along(&line, start, lean, color, self.window);
    }
}

/// Draws `plan` with its middle at `origin`.
pub(super) fn paint(plan: &Plan, marked: Marked, origin: Point<Pixels>, scale: f32, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let ink = Ink::new(cx.theme());
    let (ui, mono) = (cx.theme().font_family.clone(), cx.theme().mono_font_family.clone());
    let mut title = font(ui.clone());
    title.weight = FontWeight::SEMIBOLD;
    let fonts = Fonts { names: Letters::of(&ui), types: Letters::of(&mono), title, plain: font(ui) };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mut pen = Pen { origin, scale, window };
        // From the far blocks to the near ones.
        let mut blocks: Vec<(&Block, u8)> = plan
            .others
            .iter()
            .map(|o| {
                let chosen = o.which.is_some_and(|ix| marked.chosen == Some((o.side, ix)));
                (&o.block, if chosen { 2 } else { u8::from(marked.pointed == Some((o.side, o.which))) })
            })
            .collect();
        blocks.push((&plan.main, if plan.scrolls && marked.hot { 2 } else { 0 }));
        blocks.sort_by(|x, y| (x.0.at.0 + x.0.at.1).total_cmp(&(y.0.at.0 + y.0.at.1)));

        for (shown, strength) in &blocks {
            half(&mut pen, shown, Half::Under, *strength, marked.level, &ink, &fonts, cx);
        }
        pen.window.paint_quad(fill(bounds, ink.ground.opacity(0.28)));
        grid(&mut pen, plan, &ink);
        // The line that stands out goes over the others.
        let mut lines: Vec<(&Line, u8)> = plan.lines.iter().map(|l| (l, strength(l, &marked))).collect();
        lines.sort_by_key(|(_, strength)| *strength);
        for (line, strength) in &lines {
            on_the_plane(&mut pen, line, *strength, &ink);
        }
        for (shown, strength) in &blocks {
            half(&mut pen, shown, Half::Over, *strength, marked.level, &ink, &fonts, cx);
        }
        if let Some((side, heights)) = &plan.trace {
            trace(&mut pen, &plan.main, *side, heights, &ink);
        }
        for (at, text) in &plan.notes {
            pen.centred(text, &Set { font: &fonts.plain, size: 12., color: ink.muted }, *at, 200., cx);
        }
        if let Some(thumb) = marked.thumb {
            scroll_thumb(&mut pen, &plan.main, thumb, marked.hot, &ink);
        }
    });
}

/// 0 at rest, 1 under the pointer, 2 chosen.
fn strength(line: &Line, marked: &Marked) -> u8 {
    match line.of {
        Some((side, Some(ix))) if marked.chosen == Some((side, ix)) => 2,
        Some(of) if marked.pointed == Some(of) => 1,
        _ => 0,
    }
}

fn grid(pen: &mut Pen, plan: &Plan, ink: &Ink) {
    let (l, t, r, b) = plan.frame;
    // Every grid line that crosses the frame.
    let of = |x: f32, y: f32| (x / TILE, y / (TILE * LEAN));
    let ((left, top), (right, bottom)) = (of(l, t), of(r, b));
    let (a_low, a_high) = ((left + top) / 2., (right + bottom) / 2.);
    let (b_low, b_high) = ((top - right) / 2., (bottom - left) / 2.);
    let mut runs = Vec::new();
    for a in a_low.floor() as i32..=a_high.ceil() as i32 {
        runs.push(vec![pen.at((a as f32, b_low), 0.), pen.at((a as f32, b_high), 0.)]);
    }
    for b in b_low.floor() as i32..=b_high.ceil() as i32 {
        runs.push(vec![pen.at((a_low, b as f32), 0.), pen.at((a_high, b as f32), 0.)]);
    }
    pen.strokes(&runs, 1., ink.grid);
}

/// A relation's line, with its arrow.
fn on_the_plane(pen: &mut Pen, line: &Line, strength: u8, ink: &Ink) {
    let (width, color) = match strength {
        2 => (2., ink.accent),
        1 => (1.75, ink.text),
        _ => (1.25, ink.muted),
    };
    let run = line.path.iter().map(|p| pen.at(*p, 0.)).collect();
    pen.strokes(&[run], width, color);
    let ((a, b), (da, db)) = line.tip;
    let back = (a - da * 0.7, b - db * 0.7);
    let head = [(a, b), (back.0 - db * 0.3, back.1 + da * 0.3), (back.0 + db * 0.3, back.1 - da * 0.3)].map(|p| pen.at(p, 0.));
    pen.face(&head, color);
}

/// What of a block is on one side of the plane.
#[allow(clippy::too_many_arguments)]
fn half(pen: &mut Pen, shown: &Block, half: Half, strength: u8, level: bool, ink: &Ink, fonts: &Fonts, cx: &mut App) {
    let [far, right, front, left] = shown.corners();
    let reach = shown.reach();
    let (low, high) = if half == Half::Over { (0., reach) } else { (-reach, 0.) };
    let side = |pen: &Pen, from: Tile, to: Tile, low: f32, high: f32| [pen.at(from, low), pen.at(to, low), pen.at(to, high), pen.at(from, high)];
    let faces = [(side(pen, left, front, low, high), ink.left), (side(pen, front, right, low, high), ink.right)];
    for (corners, color) in faces {
        pen.face(&corners, color);
    }
    if half == Half::Over {
        let top = [far, right, front, left].map(|p| pen.at(p, reach));
        pen.face(&top, ink.top);
    }
    let mut between = Vec::new();
    for (ix, layer) in shown.layers.iter().enumerate() {
        let (from, to) = shown.span(ix);
        let (from_here, to_here) = (from.max(low), to.min(high));
        if layer.lit && to_here > from_here {
            for (from, to) in [(left, front), (front, right)] {
                let band = side(pen, from, to, from_here, to_here);
                pen.face(&band, ink.accent.opacity(0.2));
            }
        }
        // One line round both faces between two layers.
        if ix > 0 && to > low && to < high {
            between.push([left, front, right].map(|p| pen.at(p, to)).to_vec());
        }
    }
    pen.strokes(&between, 1., ink.layer);
    let (width, color) = match strength {
        2 => (1.5, ink.accent),
        1 => (1.25, ink.text),
        _ => (1., ink.edge),
    };
    let mut edges: Vec<Vec<Point<Pixels>>> = [left, front, right].map(|p| vec![pen.at(p, low), pen.at(p, high)]).to_vec();
    // Round the bottom, or round the block where the plane cuts it.
    edges.push([left, front, right].map(|p| pen.at(p, low)).to_vec());
    if half == Half::Over {
        edges.push([left, far, right, front, left].map(|p| pen.at(p, reach)).to_vec());
    }
    pen.strokes(&edges, width, color);
    for (ix, layer) in shown.layers.iter().enumerate().filter(|(_, l)| l.kind != Kind::Bare) {
        let (from, to) = shown.span(ix);
        let middle = (from + to) / 2.;
        // A layer in the plane counts as over it: nothing crosses its words.
        if (middle > -1.) == (half == Half::Over) {
            layer_words(pen, shown, layer, middle, level, ink, fonts, cx);
        }
    }
    if half == Half::Over {
        let (x, y) = flat(shown.at);
        let (wide, down) = shown.face();
        // The top face is a rhombus: a line has less room the further it is
        // from the middle.
        let room = |off: f32| 2. * wide * (1. - off / down) - 12.;
        let big = shown.half > 2.5;
        pen.centred(&shown.name, &Set { font: &fonts.title, size: if big { 14. } else { 13. }, color: ink.text }, (x, y - reach - 9.), room(17.), cx);
        pen.centred(&shown.note, &Set { font: &fonts.plain, size: 11.5, color: ink.muted }, (x, y - reach + 9.), room(17.), cx);
    }
}

/// A layer's name on the left face and its type on the right one.
#[allow(clippy::too_many_arguments)]
fn layer_words(pen: &mut Pen, shown: &Block, layer: &Layer, middle: f32, level: bool, ink: &Ink, fonts: &Fonts, cx: &mut App) {
    let (x, y) = flat(shown.at);
    let (wide, down) = shown.face();
    let words = layer.kind == Kind::Words;
    let (name, quiet) = if words { (ink.muted, ink.muted) } else { (ink.text, ink.quiet) };
    let (name, quiet) = (name.opacity(layer.ink), quiet.opacity(layer.ink));
    let mark = SharedString::from(layer.mark);
    let types = if words { &fonts.names } else { &fonts.types };
    let pad = 8.;
    if level {
        // The middles of the two faces are at one height, so a layer's name
        // and type stand on one level line.
        let y = y + down / 2. - middle;
        let set = Set { font: &fonts.names.font, size: 12., color: name };
        pen.centred(&layer.left, &set, (x - wide / 2. + if layer.mark.is_empty() { 0. } else { 9. }, y), wide - pad * 2. - 12., cx);
        if !layer.mark.is_empty() {
            let half = f32::from(pen.shaped(&layer.left, &set, wide - pad * 2. - 12., cx).width()) / pen.scale / 2.;
            pen.centred(&mark, &Set { font: &fonts.title, size: 9., color: quiet }, (x - wide / 2. - half - 1., y), 20., cx);
        }
        pen.centred(&layer.right, &Set { font: &types.font, size: 11., color: quiet }, (x + wide / 2., y), wide - pad * 2., cx);
        return;
    }
    // Along the left face, from its outer edge down to the front one.
    let on_left = |along: f32| (x - wide + along, y + along * LEAN - middle);
    pen.sloping(&mark, &fonts.names, 9., quiet, on_left(pad), LEAN, 20., cx);
    // Only the table's own block marks its keys: its names share one start.
    let start = if shown.half > 2.5 && !words { pad + 17. } else { pad };
    pen.sloping(&layer.left, &fonts.names, 12., name, on_left(start), LEAN, wide - start - 4., cx);
    // Along the right face, from the front edge up to its outer one.
    pen.sloping(&layer.right, types, 11., quiet, (x + pad, y + down - pad * LEAN - middle), -LEAN, wide - pad * 2., cx);
}

/// From where the chosen line meets the table, along the plane to the front
/// edge, then up or down that edge to the layers of its columns.
fn trace(pen: &mut Pen, main: &Block, side: Side, heights: &[f32], ink: &Ink) {
    let [_, right, front, left] = main.corners();
    let outer = if side == Side::Out { right } else { left };
    let mut runs = vec![vec![pen.at(outer, 0.), pen.at(front, 0.)]];
    runs.extend(heights.iter().map(|up| vec![pen.at(front, 0.), pen.at(front, *up)]));
    pen.strokes(&runs, 2., ink.accent);
}

/// How far the columns are scrolled, at the right face's outer edge.
fn scroll_thumb(pen: &mut Pen, main: &Block, (from, to): (f32, f32), hot: bool, ink: &Ink) {
    let ((x, y), (wide, down)) = (flat(main.at), main.face());
    // Between the words over the columns and the words under them.
    let (top, bottom) = (main.span(0).0, main.span(main.layers.len() - 1).1);
    let tall = top - bottom;
    let long = (tall * (to - from)).max(16.);
    let start = if to - from < 1. { (tall - long) * from / (1. - (to - from)) } else { 0. };
    let across = wide - 5.;
    let at = pen.place(x + across, y + down - across * LEAN - top + start);
    let size = size(px(3. * pen.scale), px(long * pen.scale));
    pen.window.paint_quad(fill(Bounds::new(at, size), if hot { ink.accent } else { ink.muted }));
}
