//! Drawing a `SchemaMap`'s plan: the grid, the lines on it, the blocks from
//! the far ones to the near ones, and the words upright on their front faces.
//! Colours come from the theme: three shades of a face are the background
//! with a little ink over it, more or less by the way the face is turned.
//!
//! Not here: where anything stands (`plan`), what a click or the wheel does
//! (`schema_map`).

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    App, Bounds, ContentMask, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, TruncateFrom, Window, fill, font, point, px, size,
};

use super::Side;
use super::plan::{Block, Kind, Line, Plan, TILE, Tile, flat};

/// What stands out in a frame.
#[derive(Clone, Copy, Default)]
pub(super) struct Marked {
    pub chosen: Option<(Side, usize)>,
    pub pointed: Option<(Side, Option<usize>)>,
    /// The wheel scrolls the columns: the pointer or the keyboard is on them.
    pub hot: bool,
    /// Where the columns in sight begin and end, as shares of all of them.
    pub thumb: Option<(f32, f32)>,
}

struct Ink {
    grid: Hsla,
    top: Hsla,
    front: Hsla,
    left: Hsla,
    right: Hsla,
    edge: Hsla,
    layer: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
}

impl Ink {
    fn new(theme: &Theme) -> Self {
        let over = |strength: f32| theme.background.blend(theme.foreground.opacity(strength));
        // Light from the upper left: in the dark theme more ink is lighter,
        // in the light one darker.
        let (top, left, front, right) = if theme.is_dark() { (0.20, 0.14, 0.09, 0.05) } else { (0.02, 0.07, 0.04, 0.14) };
        Self {
            grid: theme.border.opacity(0.55),
            top: over(top),
            front: over(front),
            left: over(left),
            right: over(right),
            edge: over(0.38),
            layer: over(0.18),
            text: theme.foreground,
            muted: theme.muted_foreground,
            accent: theme.primary,
        }
    }
}

/// How a line of words is set.
struct Words {
    font: Font,
    size: f32,
    color: Hsla,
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

    fn strokes(&mut self, runs: &[Vec<Point<Pixels>>], width: f32, color: Hsla, dashed: bool) {
        let mut path = PathBuilder::stroke(px(width));
        if dashed {
            path = path.dash_array(&[px(3.), px(3.)]);
        }
        for run in runs.iter().filter(|run| run.len() > 1) {
            path.add_polygon(run, false);
        }
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    /// `text` on one line in a box `height` tall, cut with "…" where it is
    /// wider than `room`; `right` sets it against the box's right end.
    /// Returns the width it took.
    #[allow(clippy::too_many_arguments)]
    fn words(&mut self, text: &SharedString, set: &Words, (x, y): (f32, f32), room: f32, height: f32, right: bool, cx: &mut App) -> f32 {
        if text.is_empty() || room <= 0. {
            return 0.;
        }
        let (size, max) = (px(set.size * self.scale), px(room * self.scale));
        let run = TextRun { len: text.len(), font: set.font.clone(), color: set.color, ..Default::default() };
        let mut line = self.window.text_system().shape_line(text.clone(), size, std::slice::from_ref(&run), None);
        if line.width() > max {
            let mut wrapper = cx.text_system().line_wrapper(set.font.clone(), size);
            let (short, runs) = wrapper.truncate_line(text.clone(), max, "…", std::slice::from_ref(&run), TruncateFrom::End);
            line = self.window.text_system().shape_line(short, size, &runs, None);
        }
        let took = f32::from(line.width()) / self.scale;
        let at = self.place(if right { x + room - took } else { x }, y);
        _ = line.paint(at, px(height * self.scale), TextAlign::Left, None, self.window, cx);
        took
    }
}

/// Draws `plan` with the stack's centre at `origin`.
pub(super) fn paint(plan: &Plan, marked: Marked, origin: Point<Pixels>, scale: f32, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let ink = Ink::new(cx.theme());
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mut pen = Pen { origin, scale, window };
        grid(&mut pen, plan, &ink);
        let words = Words { font: font(cx.theme().font_family.clone()), size: 12., color: ink.muted };
        for (at, text) in &plan.notes {
            let (x, y) = flat(*at);
            let half = 90.;
            // Centred: measured by what it takes from the middle.
            let run = TextRun { len: text.len(), font: words.font.clone(), color: words.color, ..Default::default() };
            let wide = f32::from(pen.window.text_system().shape_line(text.clone(), px(words.size * scale), &[run], None).width()) / scale;
            pen.words(text, &words, (x - wide.min(half * 2.) / 2., y), half * 2., 16., false, cx);
        }
        // The line that stands out goes over the others.
        let mut lines: Vec<(&Line, u8)> = plan.lines.iter().map(|l| (l, strength(l, &marked))).collect();
        lines.sort_by_key(|(_, strength)| *strength);
        for (line, strength) in &lines {
            on_the_grid(&mut pen, line, *strength, &ink);
        }
        // From the far ones to the near ones.
        let mut blocks: Vec<(&Block, u8, bool)> = plan
            .others
            .iter()
            .map(|o| {
                let chosen = o.which.is_some_and(|ix| marked.chosen == Some((o.side, ix)));
                let strength = if chosen { 2 } else { u8::from(marked.pointed == Some((o.side, o.which))) };
                (&o.block, strength, false)
            })
            .collect();
        blocks.push((&plan.stack, if plan.scrolls && marked.hot { 2 } else { 0 }, true));
        blocks.sort_by(|x, y| (x.0.at.0 + x.0.at.1).total_cmp(&(y.0.at.0 + y.0.at.1)));
        for (shown, strength, main) in blocks {
            block(&mut pen, shown, strength, main, &ink, cx);
        }
        for (line, strength) in &lines {
            up_the_stack(&mut pen, plan, line, *strength, &ink);
        }
        if let Some(thumb) = marked.thumb {
            scroll_thumb(&mut pen, plan, thumb, marked.hot, &ink);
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

fn line_look(strength: u8, ink: &Ink) -> (f32, Hsla) {
    match strength {
        2 => (2., ink.accent),
        1 => (1.5, ink.text),
        _ => (1.25, ink.muted),
    }
}

fn grid(pen: &mut Pen, plan: &Plan, ink: &Ink) {
    let (l, t, r, b) = plan.frame;
    // Every tile line that crosses the frame.
    let (low, high) = ((l / TILE + t * 2. / TILE) / 2., (r / TILE + b * 2. / TILE) / 2.);
    let (across_low, across_high) = ((t * 2. / TILE - r / TILE) / 2., (b * 2. / TILE - l / TILE) / 2.);
    let mut runs = Vec::new();
    for a in low.floor() as i32..=high.ceil() as i32 {
        runs.push(vec![pen.at((a as f32, across_low), 0.), pen.at((a as f32, across_high), 0.)]);
    }
    for b in across_low.floor() as i32..=across_high.ceil() as i32 {
        runs.push(vec![pen.at((low, b as f32), 0.), pen.at((high, b as f32), 0.)]);
    }
    pen.strokes(&runs, 1., ink.grid, false);
}

/// A line's way on the grid, with its direction at the end.
fn on_the_grid(pen: &mut Pen, line: &Line, strength: u8, ink: &Ink) {
    let (width, color) = line_look(strength, ink);
    let run = line.path.iter().map(|p| pen.at(*p, 0.)).collect();
    pen.strokes(&[run], width, color, false);
    let [.., from, tip] = line.path.as_slice() else { return };
    let (da, db) = (tip.0 - from.0, tip.1 - from.1);
    let long = da.hypot(db).max(0.001);
    let (da, db) = (da / long, db / long);
    let back = (tip.0 - da * 0.6, tip.1 - db * 0.6);
    let head = [*tip, (back.0 - db * 0.28, back.1 + da * 0.28), (back.0 + db * 0.28, back.1 - da * 0.28)];
    let head = head.map(|p| pen.at(p, 0.));
    pen.face(&head, color);
}

/// From the grid up a side face to the column's layer, then along that layer
/// to the front face. Dashed to a column that is out of sight.
fn up_the_stack(pen: &mut Pen, plan: &Plan, line: &Line, strength: u8, ink: &Ink) {
    let (width, color) = line_look(strength, ink);
    let [_, _, right, left, _] = plan.stack.outline();
    for riser in &line.risers {
        let (low, high) = plan.stack.span(riser.layer);
        let up = (low + high) / 2.;
        let front = if riser.foot.0 > riser.foot.1 { right } else { left };
        let run = vec![pen.at(riser.foot, 0.), pen.at(riser.foot, up), pen.at(front, up)];
        pen.strokes(&[run], width, color, riser.hidden);
    }
}

fn block(pen: &mut Pen, shown: &Block, strength: u8, main: bool, ink: &Ink, cx: &mut App) {
    let [far, right, front_right, front_left, left] = shown.outline();
    let high = shown.height();
    let side = |pen: &Pen, from: Tile, to: Tile, low: f32, high: f32| [pen.at(from, low), pen.at(to, low), pen.at(to, high), pen.at(from, high)];
    let faces = [
        (side(pen, left, front_left, 0., high), ink.left),
        (side(pen, front_right, right, 0., high), ink.right),
        (side(pen, front_left, front_right, 0., high), ink.front),
    ];
    for (corners, color) in faces {
        pen.face(&corners, color);
    }
    let top = [far, right, front_right, front_left, left].map(|p| pen.at(p, high));
    pen.face(&top, ink.top);
    for (ix, _) in shown.layers.iter().enumerate().filter(|(_, l)| l.lit) {
        let (low, high) = shown.span(ix);
        let corners = side(pen, front_left, front_right, low, high);
        pen.face(&corners, ink.accent.opacity(0.18));
    }
    // One line round the three faces between two layers.
    let between: Vec<Vec<Point<Pixels>>> = (1..shown.layers.len())
        .map(|ix| {
            let up = shown.span(ix).1;
            [left, front_left, front_right, right].map(|p| pen.at(p, up)).to_vec()
        })
        .collect();
    pen.strokes(&between, 1., ink.layer, false);
    let (width, color) = match strength {
        2 => (1.5, ink.accent),
        1 => (1.25, ink.text),
        _ => (1., ink.edge),
    };
    let mut around = top.to_vec();
    around.push(top[0]);
    let uprights = [left, front_left, front_right, right].map(|p| vec![pen.at(p, high), pen.at(p, 0.)]);
    let foot = [left, front_left, front_right, right].map(|p| pen.at(p, 0.)).to_vec();
    let mut edges = vec![around, foot];
    edges.extend(uprights);
    pen.strokes(&edges, width, color, false);
    front_words(pen, shown, main, ink, cx);
}

/// Each layer's words, upright on the front face.
fn front_words(pen: &mut Pen, shown: &Block, main: bool, ink: &Ink, cx: &mut App) {
    let (ui, mono) = (font(cx.theme().font_family.clone()), font(cx.theme().mono_font_family.clone()));
    let mut strong = ui.clone();
    strong.weight = FontWeight::SEMIBOLD;
    let (x, _) = flat(shown.at);
    let (bottom, half) = (shown.frame().3, shown.cut * TILE);
    let pad = 8.;
    for (ix, layer) in shown.layers.iter().enumerate().filter(|(_, l)| l.kind != Kind::Thin) {
        let up = shown.span(ix).1;
        let y = bottom - up;
        let mut left = x - half + pad;
        let mut room = half * 2. - pad * 2.;
        let quiet = ink.muted.opacity(layer.ink);
        // The scroll thumb stands in the padding: words never touch it.
        let note = Words { font: if layer.kind == Kind::Column { mono.clone() } else { ui.clone() }, size: 11.5, color: quiet };
        if !layer.note.is_empty() {
            // Against the right end, in half the width at most.
            let most = room * 0.5;
            room -= pen.words(&layer.note, &note, (left + room - most, y), most, layer.height, true, cx) + pad;
        }
        if main && layer.kind == Kind::Column {
            let mark = Words { font: strong.clone(), size: 9.5, color: quiet };
            pen.words(&SharedString::from(layer.mark), &mark, (left, y), 20., layer.height, false, cx);
            left += 20.;
            room -= 20.;
        }
        let (font, size, color) = match layer.kind {
            Kind::Name => (strong.clone(), if main { 14. } else { 13. }, ink.text),
            Kind::Words | Kind::Thin => (ui.clone(), 12., ink.muted),
            Kind::Column => (ui.clone(), if main { 13. } else { 12. }, ink.text),
        };
        pen.words(&layer.text, &Words { font, size, color: color.opacity(layer.ink) }, (left, y), room, layer.height, false, cx);
    }
}

/// How far the columns are scrolled, at the front face's right edge.
fn scroll_thumb(pen: &mut Pen, plan: &Plan, (from, to): (f32, f32), hot: bool, ink: &Ink) {
    let (.., bottom) = plan.stack.frame();
    // The columns lie between the words over them and the words under them.
    let (over, under) = (plan.stack.span(1).0, plan.stack.span(plan.stack.layers.len() - 1).1);
    let tall = over - under;
    let long = (tall * (to - from)).max(16.);
    let start = (tall - long) * if to - from < 1. { from / (1. - (to - from)) } else { 0. };
    let x = plan.stack.cut * TILE - 4.;
    let at = pen.place(x, bottom - over + start);
    let size = size(px(3. * pen.scale), px(long * pen.scale));
    pen.window.paint_quad(fill(Bounds::new(at, size), if hot { ink.accent } else { ink.muted.opacity(0.6) }));
}
