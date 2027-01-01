//! Drawing a `SchemaMap`'s plan, in passes: what hangs under the grid's
//! plane; the plane itself, a thin wash with the grid and the lines on it, so
//! that the lower halves are seen through it; and what stands over the plane.
//! The column under the pointer is a solid row round both faces with a seam
//! over and under it, as the app's own icon has one row lit.
//!
//! One family of surfaces: a face is a card's or a panel's own colour, the
//! same on every table (the one in the middle is told by its place and size);
//! corners are round in the grid's own projection; layers are parted by seams
//! in the ground's colour, not by lines. One typeface, Inter.
//!
//! The plan is scaled, never a picture of it, so all is sharp at any zoom; far
//! out only the tables' names are left, at a size that can be read.
//!
//! Not here: where anything stands (`plan`), what of it is in sight (`sight`),
//! how letters follow a slope (`lettering`), what a click or the wheel does
//! (`schema_map`, `place`).

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    App, Bounds, ContentMask, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, TruncateFrom, Window, fill, font,
    linear_color_stop, linear_gradient, point, px, size,
};

use super::Side;
use super::lettering;
use super::place::Shown;
use super::plan::{Block, CELL, LAYER, LEAN, Layer, Line, Mark, Plan, Pointed, Spot, Whose, flat};
use super::sight::{Frame, WORDS};
use crate::Accent;

/// The radius of a block's corners and of a line's bends, in cells.
const ROUND: f32 = 0.8;
/// The seam between two layers, in design pixels.
const SEAM: f32 = 1.5;
/// How much of the ground the plane lays over what hangs under it.
const WASH: f32 = 0.25;
/// How strong the words under the plane are.
const UNDER: f32 = 0.92;

/// What stands out in a frame.
#[derive(Clone, Copy, Default)]
pub(super) struct Marked {
    pub chosen: Option<(Side, usize)>,
    pub pointed: Option<Pointed>,
    /// The related table the keyboard is on.
    pub focused: Option<(Side, Option<usize>)>,
    /// The wheel scrolls the columns: the pointer or the keyboard is on them.
    pub hot: bool,
    /// Where the columns in sight begin and end, as shares of all of them.
    pub thumb: Option<(f32, f32)>,
}

/// The three faces' colours.
#[derive(Clone, Copy)]
struct Faces {
    top: Hsla,
    left: Hsla,
    right: Hsla,
}

struct Ink {
    ground: Hsla,
    grid: Hsla,
    seam: Hsla,
    faces: Faces,
    /// How much of the text's colour is in every other row.
    stripe: f32,
    edge: Hsla,
    text: Hsla,
    types: Hsla,
    /// The words under a table's name.
    note: Hsla,
    muted: Hsla,
    /// The accent as a fill or a wash; lines and marks take `ring`.
    accent: Hsla,
    on_accent: Hsla,
    /// The fill of the row under the pointer.
    lit: Hsla,
    /// How far a tying row steps toward the ground, on the left and right.
    tie: (f32, f32),
    primary_key: Hsla,
    foreign_key: Hsla,
    ring: Hsla,
}

/// `color` with a share of `more` in it.
fn with(color: Hsla, more: Hsla, share: f32) -> Hsla {
    color.blend(more.opacity(share))
}

impl Ink {
    fn new(theme: &Theme) -> Self {
        let dark = theme.is_dark();
        // Light from above and the left.
        let faces = if dark {
            // Well over the ground on all three, or only the top is a surface.
            Faces { top: with(theme.secondary, theme.foreground, 0.05), left: with(theme.popover, theme.secondary, 0.8), right: with(theme.group_box, theme.secondary, 0.35) }
        } else {
            Faces { top: theme.popover, left: with(theme.popover, theme.group_box, 0.55), right: with(theme.group_box, theme.popover, 0.1) }
        };
        Self {
            ground: theme.background,
            // Quiet: the tables are what is read.
            grid: theme.border.opacity(if dark { 0.6 } else { 0.42 }),
            // Lighter than the faces by day, darker by night.
            seam: if dark { theme.background } else { theme.popover },
            faces,
            // Lighter by night, darker by day.
            stripe: if dark { 0.07 } else { 0.085 },
            edge: with(theme.input, theme.foreground, 0.06),
            text: theme.foreground,
            types: with(theme.muted_foreground, theme.foreground, 0.3),
            // The top faces are the brightest by night.
            note: if dark { with(theme.muted_foreground, theme.foreground, 0.5) } else { theme.muted_foreground },
            muted: theme.muted_foreground,
            accent: theme.primary,
            on_accent: theme.primary_foreground,
            // A step on from the tying rows: lighter by night, darker by day.
            lit: if dark { theme.primary_hover } else { theme.primary_active },
            tie: if dark { (0.12, 0.12) } else { (0.06, 0.10) },
            primary_key: Accent::PrimaryKey.hex(dark),
            foreign_key: Accent::ForeignKey.hex(dark),
            ring: theme.ring,
        }
    }
}

impl Ink {
    /// The left and the right face of the row under the pointer.
    fn pointed(&self) -> (Hsla, Hsla) {
        (self.lit, with(self.lit, self.ground, 0.06))
    }

    /// Of a column that ties two tables: the same accent, a step toward the
    /// ground. A longer step would take the words on it under 4.5 to 1.
    fn tied(&self) -> (Hsla, Hsla) {
        (with(self.accent, self.ground, self.tie.0), with(self.accent, self.ground, self.tie.1))
    }

    /// The top face of the table chosen.
    fn chosen(&self) -> Hsla {
        with(self.faces.top, self.accent, 0.32)
    }

    /// The side faces of every other row: a quiet shade of the faces.
    fn striped(&self, faces: Faces) -> Faces {
        Faces { top: faces.top, left: with(faces.left, self.text, self.stripe), right: with(faces.right, self.text, self.stripe) }
    }

    /// "PK" and "FK" on such a row.
    fn on_striped(&self, hue: Hsla) -> Hsla {
        with(hue, self.text, 0.25)
    }
}

/// The part of the blocks a pass draws.
#[derive(Clone, Copy, PartialEq)]
enum Half {
    Under,
    Over,
}

struct Pen<'a> {
    /// The middle table's middle on screen.
    origin: Point<Pixels>,
    /// A design pixel on screen.
    scale: f32,
    zoom: f32,
    /// Near enough for the columns' words.
    words: bool,
    /// Sloping words by colour, not painted yet.
    written: Vec<(Hsla, PathBuilder)>,
    window: &'a mut Window,
}

impl Pen<'_> {
    fn at(&self, spot: Spot, up: f32) -> Point<Pixels> {
        let (x, y) = flat(spot);
        self.place(x, y - up)
    }

    fn place(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.origin.x + px(x * self.scale), self.origin.y + px(y * self.scale))
    }

    fn fill(&mut self, path: PathBuilder, color: impl Into<gpui_kit::Background>) {
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    /// Level words, their middle at `(x, y)`, cut with "…" at `room`.
    #[allow(clippy::too_many_arguments)]
    fn level(&mut self, text: &SharedString, size: f32, strong: bool, color: Hsla, (x, y): (f32, f32), room: f32, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        // A quoted name may hold a line break, which a line must not.
        let text = &if text.contains(char::is_control) { SharedString::from(text.replace(char::is_control, " ")) } else { text.clone() };
        let mut face = font(cx.theme().font_family.clone());
        if strong {
            face.weight = FontWeight::SEMIBOLD;
        }
        let (size, max) = (px(size * self.scale), px(room.max(0.) * self.scale));
        let run = TextRun { len: text.len(), font: face.clone(), color, ..Default::default() };
        let mut line = self.window.text_system().shape_line(text.clone(), size, std::slice::from_ref(&run), None);
        if line.width() > max {
            let mut wrapper = cx.text_system().line_wrapper(face, size);
            let (short, runs) = wrapper.truncate_line(text.clone(), max, "…", std::slice::from_ref(&run), TruncateFrom::End);
            line = self.window.text_system().shape_line(short, size, &runs, None);
        }
        let (middle, tall) = (self.place(x, y), size * 1.5);
        let at = point(middle.x - line.width() * 0.5, middle.y - tall * 0.5);
        _ = line.paint(at, tall, TextAlign::Left, None, self.window, cx);
    }

    /// Words along a face from `(x, y)`, the middle of their left end, going
    /// down by `lean` for each pixel to the right.
    #[allow(clippy::too_many_arguments)]
    fn along(&mut self, text: &SharedString, size: f32, color: Hsla, (x, y): (f32, f32), lean: f32, room: f32, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        if !lettering::can_draw(text) {
            // Letters Inter lacks: level, their middle on the slope.
            return self.level(text, size, false, color, (x + room / 2., y + room / 2. * lean), room, cx);
        }
        let start = self.place(x, y);
        let (text, size) = lettering::fit(text, size, room);
        let at = self.written.iter().position(|(written, _)| *written == color).unwrap_or_else(|| {
            self.written.push((color, lettering::page()));
            self.written.len() - 1
        });
        lettering::write(&text, size * self.scale, start, lean, &mut self.written[at].1);
    }

    /// Paints the sloping words written since the last time: one path for
    /// each colour, however many lines.
    fn paint_written(&mut self) {
        for (color, page) in std::mem::take(&mut self.written) {
            self.fill(page, color);
        }
    }
}

/// A block's rim at one height: the points of its round corners.
struct Rim {
    /// The outer end of the left face, its corner's control and end.
    left: [Point<Pixels>; 3],
    /// The front corner: where it begins, its first control, its middle, its
    /// second control and its end; and the sharp corner it rounds.
    front: [Point<Pixels>; 5],
    sharp: Point<Pixels>,
    /// The right face's corner's start and control, and the outer end.
    right: [Point<Pixels>; 3],
}

impl Rim {
    fn of(pen: &Pen, block: &Block, up: f32) -> Self {
        let ((a, b), h, r) = ((block.at.0 as f32, block.at.1 as f32), block.half as f32, ROUND);
        let at = |da: f32, db: f32| pen.at((a + da, b + db), up);
        Self {
            left: [at(-h + r / 4., h - r / 4.), at(-h + r / 2., h), at(-h + r, h)],
            front: [at(h - r, h), at(h - r / 2., h), at(h - r / 4., h - r / 4.), at(h, h - r / 2.), at(h, h - r)],
            sharp: at(h, h),
            right: [at(h, -h + r), at(h, -h + r / 2.), at(h - r / 4., -h + r / 4.)],
        }
    }

    /// Along the front, from the left end to the right one.
    fn along(&self, path: &mut PathBuilder) {
        path.move_to(self.left[0]);
        path.curve_to(self.left[2], self.left[1]);
        path.line_to(self.front[0]);
        path.curve_to(self.front[2], self.front[1]);
        path.curve_to(self.front[4], self.front[3]);
        path.line_to(self.right[0]);
        path.curve_to(self.right[2], self.right[1]);
    }
}

/// The two side faces between two heights, running into each other at the
/// round front edge.
fn walls(pen: &mut Pen, block: &Block, low: f32, high: f32, left: Hsla, right: Hsla) {
    let (top, bottom) = (Rim::of(pen, block, high), Rim::of(pen, block, low));
    let mut path = PathBuilder::fill();
    path.move_to(top.left[0]);
    path.curve_to(top.left[2], top.left[1]);
    path.line_to(top.front[0]);
    path.curve_to(top.front[2], top.front[1]);
    path.line_to(bottom.front[2]);
    path.curve_to(bottom.front[0], bottom.front[1]);
    path.line_to(bottom.left[2]);
    path.curve_to(bottom.left[0], bottom.left[1]);
    path.close();
    pen.fill(path, left);
    let mut path = PathBuilder::fill();
    path.move_to(top.front[2]);
    path.curve_to(top.front[4], top.front[3]);
    path.line_to(top.right[0]);
    path.curve_to(top.right[2], top.right[1]);
    path.line_to(bottom.right[2]);
    path.curve_to(bottom.right[0], bottom.right[1]);
    path.line_to(bottom.front[4]);
    path.curve_to(bottom.front[2], bottom.front[3]);
    path.close();
    pen.fill(path, right);
    let mut path = PathBuilder::fill();
    path.move_to(top.front[0]);
    path.curve_to(top.front[4], top.sharp);
    path.line_to(bottom.front[4]);
    path.curve_to(bottom.front[0], bottom.sharp);
    path.close();
    pen.fill(path, linear_gradient(90., linear_color_stop(left, 0.), linear_color_stop(right, 1.)));
}

/// The top face's outline.
fn lid(pen: &Pen, block: &Block, up: f32, mut path: PathBuilder) -> PathBuilder {
    let ((a, b), h, r) = ((block.at.0 as f32, block.at.1 as f32), block.half as f32, ROUND);
    let at = |da: f32, db: f32| pen.at((a + da, b + db), up);
    path.move_to(at(-h + r, -h));
    for (line, turn, end) in
        [((h - r, -h), (h, -h), (h, -h + r)), ((h, h - r), (h, h), (h - r, h)), ((-h + r, h), (-h, h), (-h, h - r)), ((-h, -h + r), (-h, -h), (-h + r, -h))]
    {
        path.line_to(at(line.0, line.1));
        path.curve_to(at(end.0, end.1), at(turn.0, turn.1));
    }
    path.close();
    path
}

/// Draws what of `plan` is in sight, and the grid all over the pane.
pub(super) fn paint(plan: &Plan, marked: Marked, sight: &Shown, window: &mut Window, cx: &mut App) {
    let ink = Ink::new(cx.theme());
    let bounds = sight.bounds;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let origin = sight.origin(window.scale_factor());
        let zoom = sight.sight.zoom;
        let mut pen = Pen { origin, scale: sight.scale(), zoom, words: zoom >= WORDS, written: Vec::new(), window };
        // What is out of sight costs nothing.
        let mut blocks = plan.blocks();
        blocks.retain(|(_, block)| sight.sight.sees(block.frame(), sight.pane));
        for (_, shown) in &blocks {
            faces(&mut pen, shown, Half::Under, false, &ink);
        }
        pen.window.paint_quad(fill(bounds, ink.ground.opacity(WASH)));
        grid(&mut pen, sight.sight.frame(sight.pane), &ink);
        // The line that stands out goes over the others.
        let mut lines: Vec<(&Line, u8)> = plan.lines.iter().map(|l| (l, strength(l, &marked))).collect();
        lines.sort_by_key(|(_, strength)| *strength);
        for (line, strength) in lines {
            relation(&mut pen, line, strength, &ink);
        }
        // The grid passes over the lower faces, but not through their words,
        // their solid rows and outlines. No two blocks touch, so those can
        // wait until here.
        for (whose, shown) in &blocks {
            ties(&mut pen, shown, Half::Under, &ink);
            edges(&mut pen, shown, Half::Under, outline(*whose, &marked, plan, &ink), &ink);
            words(&mut pen, shown, Half::Under, false, &ink, cx);
        }
        pen.paint_written();
        for (whose, shown) in &blocks {
            let chosen = is_chosen(*whose, &marked);
            faces(&mut pen, shown, Half::Over, chosen, &ink);
            ties(&mut pen, shown, Half::Over, &ink);
            edges(&mut pen, shown, Half::Over, outline(*whose, &marked, plan, &ink), &ink);
            words(&mut pen, shown, Half::Over, chosen, &ink, cx);
            // Before a nearer block is laid over them.
            pen.paint_written();
            if let Some(Pointed { block, column: Some(ix) }) = marked.pointed
                && block == *whose
                && ix < shown.layers.len()
            {
                lit_row(&mut pen, shown, ix, &ink, cx);
            }
        }
        if !pen.words {
            return;
        }
        for ((x, y), text) in &plan.notes {
            pen.level(text, 11.5, false, ink.muted, (*x, *y), 240., cx);
        }
        if let Some(thumb) = marked.thumb {
            scroll_thumb(&mut pen, &plan.main, thumb, marked.hot, &ink);
        }
    });
}

fn is_chosen(whose: Whose, marked: &Marked) -> bool {
    matches!((whose, marked.chosen), (Some((side, Some(ix))), Some(chosen)) if chosen == (side, ix))
}

/// A block's outline: its width and colour.
fn outline(whose: Whose, marked: &Marked, plan: &Plan, ink: &Ink) -> (f32, Hsla) {
    if is_chosen(whose, marked) {
        (2.25, ink.ring)
    } else if whose.is_some() && whose == marked.focused {
        (2., ink.ring)
    } else if whose.is_none() && plan.scrolls && marked.hot {
        (1.25, ink.ring)
    } else if marked.pointed.is_some_and(|p| p.block == whose) {
        (1., ink.muted)
    } else {
        (1., ink.edge)
    }
}

/// 0 at rest, 1 under the pointer, 2 chosen.
fn strength(line: &Line, marked: &Marked) -> u8 {
    match line.of {
        Some((side, Some(ix))) if marked.chosen == Some((side, ix)) => 2,
        Some(of) if marked.pointed.is_some_and(|p| p.block == Some(of)) => 1,
        _ => 0,
    }
}

/// The grid lines that cross the pane, and of each only what does. Seen from
/// further away, every second line grows faint and is gone before the lines
/// are a haze; those left are lines of the same grid.
fn grid(pen: &mut Pen, (left, top, right, bottom): Frame, ink: &Ink) {
    /// On screen, how far apart lines are when every second one starts to go.
    const WIDE: f32 = 30.;
    /// And when it is gone.
    const CLOSE: f32 = 20.;
    let mut step = 1;
    while 2. * CELL * pen.zoom * (step as f32) < CLOSE {
        step *= 2;
    }
    let faint = ((2. * CELL * pen.zoom * step as f32 - CLOSE) / (WIDE - CLOSE)).clamp(0., 1.);
    // The pane in cells: x is a - b, y is a + b.
    let (x0, x1) = (left / CELL, right / CELL);
    let (y0, y1) = (top / (CELL * LEAN), bottom / (CELL * LEAN));
    let (mut kept, mut going) = (PathBuilder::stroke(px(1.)), PathBuilder::stroke(px(1.)));
    let mut line = |n: i32, from: Spot, to: Spot| {
        let path = if n.rem_euclid(2 * step) == 0 { &mut kept } else { &mut going };
        path.move_to(pen.at(from, 0.));
        path.line_to(pen.at(to, 0.));
    };
    let lines = |from: f32, to: f32| (from / step as f32).ceil() as i32..=(to / step as f32).floor() as i32;
    for n in lines((x0 + y0) / 2., (x1 + y1) / 2.) {
        let a = (n * step) as f32;
        let (from, to) = ((a - x1).max(y0 - a), (a - x0).min(y1 - a));
        if from < to {
            line(n * step, (a, from), (a, to));
        }
    }
    for n in lines((y0 - x1) / 2., (y1 - x0) / 2.) {
        let b = (n * step) as f32;
        let (from, to) = ((b + x0).max(y0 - b), (b + x1).min(y1 - b));
        if from < to {
            line(n * step, (from, b), (to, b));
        }
    }
    pen.fill(kept, ink.grid);
    if faint > 0. {
        pen.fill(going, ink.grid.opacity(faint));
    }
}

/// A relation's line, round at its bends, with its arrow. It has the colour
/// of the key the table in the middle has in it, and a head of its own: solid
/// where a foreign key leaves, open where the table's own key is pointed to.
fn relation(pen: &mut Pen, line: &Line, strength: u8, ink: &Ink) {
    let arrives = matches!(line.of, Some((Side::In, _)));
    let hue = if arrives { ink.primary_key } else { ink.foreign_key };
    let (width, color) = match strength {
        2 => (2.25, hue),
        1 => (1.75, hue),
        _ => (1.5, with(ink.ground, hue, 0.72)),
    };
    let ([first, ..], [.., from, tip]) = (line.path.as_slice(), line.path.as_slice()) else { return };
    // A point `ROUND` cells from `corner` toward `to`, or half way.
    let near = |corner: Spot, to: Spot| {
        let (a, b) = (to.0 - corner.0, to.1 - corner.1);
        let long = a.hypot(b).max(0.001);
        let share = ROUND.min(long / 2.) / long;
        (corner.0 + a * share, corner.1 + b * share)
    };
    let mut path = PathBuilder::stroke(px(width * pen.zoom.clamp(0.8, 1.6)));
    path.move_to(pen.at(*first, 0.));
    for bend in line.path.windows(3) {
        path.line_to(pen.at(near(bend[1], bend[0]), 0.));
        path.curve_to(pen.at(near(bend[1], bend[2]), 0.), pen.at(bend[1], 0.));
    }
    path.line_to(pen.at(*tip, 0.));
    pen.fill(path, color);
    arrow(pen, *from, *tip, color, if arrives { ink.ground } else { color });
}

/// An arrow's head, lying in the plane: its outline and what fills it.
fn arrow(pen: &mut Pen, from: Spot, tip: Spot, color: Hsla, inside: Hsla) {
    let (a, b) = (tip.0 - from.0, tip.1 - from.1);
    let long = a.hypot(b).max(0.001);
    let (a, b) = (a / long, b / long);
    let back = (tip.0 - a * 0.85, tip.1 - b * 0.85);
    let corners = [tip, (back.0 - b * 0.38, back.1 + a * 0.38), (back.0 + b * 0.38, back.1 - a * 0.38)].map(|spot| pen.at(spot, 0.));
    for (mut path, color) in [(PathBuilder::fill(), inside), (PathBuilder::stroke(px(1.5)), color)] {
        path.add_polygon(&corners, true);
        pen.fill(path, color);
    }
}

/// Whether layer `ix` is in this half.
fn holds(shown: &Block, half: Half, ix: usize) -> bool {
    (shown.top_of(ix) > 0.) == (half == Half::Over)
}

/// Where this half begins and ends, from the plane; `None` for the lower half
/// of a block that stands on it.
fn extent(shown: &Block, half: Half) -> Option<(f32, f32)> {
    match half {
        Half::Over => Some((0., shown.over())),
        Half::Under => (shown.under() > 0.).then(|| (-shown.under(), 0.)),
    }
}

/// One layer solid on both faces, a seam over and under it, as the app's own
/// icon has one row lit.
fn solid_row(pen: &mut Pen, shown: &Block, ix: usize, (left, right): (Hsla, Hsla), ink: &Ink) {
    let top = shown.top_of(ix);
    walls(pen, shown, top - LAYER, top, ink.seam, ink.seam);
    walls(pen, shown, top - LAYER + SEAM, top - SEAM, left, right);
}

/// The columns that tie two tables, on one side of the plane. Under it they
/// are laid over the wash and the grid, so they look the same as over it.
fn ties(pen: &mut Pen, shown: &Block, half: Half, ink: &Ink) {
    for (ix, _) in shown.layers.iter().enumerate().filter(|(ix, layer)| layer.lit && holds(shown, half, *ix)) {
        solid_row(pen, shown, ix, ink.tied(), ink);
    }
}

/// The faces of a block on one side of the plane, with their seams. Columns
/// that tie two tables stand out in every related table, so what tells the
/// `chosen` one is its top face, its outline and its line.
fn faces(pen: &mut Pen, shown: &Block, half: Half, chosen: bool, ink: &Ink) {
    let faces = ink.faces;
    let Some((low, high)) = extent(shown, half) else { return };
    walls(pen, shown, low, high, faces.left, faces.right);
    let striped = ink.striped(faces);
    for (ix, _) in shown.layers.iter().enumerate().filter(|(ix, l)| l.striped && !l.lit && holds(shown, half, *ix)) {
        let top = shown.top_of(ix);
        walls(pen, shown, top - LAYER, top, striped.left, striped.right);
    }
    // Seams, but not where the plane is, which has an edge of its own.
    let mut seams = PathBuilder::stroke(px(SEAM * pen.scale));
    for ix in (1..shown.layers.len()).filter(|ix| shown.top_of(*ix) != 0. && holds(shown, half, *ix)) {
        Rim::of(pen, shown, shown.top_of(ix)).along(&mut seams);
    }
    pen.fill(seams, ink.seam);
    if half == Half::Over {
        let path = lid(pen, shown, high, PathBuilder::fill());
        pen.fill(path, if chosen { ink.chosen() } else { faces.top });
    }
}

/// The outline of a block on one side of the plane.
fn edges(pen: &mut Pen, shown: &Block, half: Half, (width, edge): (f32, Hsla), ink: &Ink) {
    let Some((low, high)) = extent(shown, half) else { return };
    if half == Half::Over {
        let path = lid(pen, shown, high, PathBuilder::stroke(px(width)));
        pen.fill(path, edge);
    }
    let mut around = PathBuilder::stroke(px(width));
    let (top, bottom) = (Rim::of(pen, shown, high), Rim::of(pen, shown, low));
    around.move_to(top.left[0]);
    around.line_to(bottom.left[0]);
    around.move_to(top.right[2]);
    around.line_to(bottom.right[2]);
    if half == Half::Over && shown.under() > 0. {
        // Where the plane cuts the block: quiet, whatever its outline says.
        let mut cut = PathBuilder::stroke(px(1.));
        bottom.along(&mut cut);
        pen.fill(cut, ink.edge);
    } else {
        bottom.along(&mut around);
    }
    pen.fill(around, edge);
}

/// The words of a block on one side of the plane; under it they are a little
/// fainter, as the faces are, but not those on a solid row.
fn words(pen: &mut Pen, shown: &Block, half: Half, chosen: bool, ink: &Ink, cx: &mut App) {
    if !pen.words {
        // The name alone, as large on screen as it is in the app's lists.
        if half == Half::Over {
            let ((x, y), (wide, _)) = (shown.middle(), shown.face());
            let size = if shown.is_main() { 13. } else { 11.5 } / pen.zoom;
            pen.level(&shown.name, size, true, ink.text, (x, y - shown.over()), 2. * wide - 8., cx);
        }
        return;
    }
    // Not fainter: small words need 4.5 to 1 on both themes' darker face.
    let strong = if half == Half::Over { 1. } else { UNDER };
    for (ix, layer) in shown.layers.iter().enumerate().filter(|(ix, _)| holds(shown, half, *ix)) {
        let (strong, solid) = if layer.lit { (1., Some(ink.on_accent)) } else { (strong * layer.ink, None) };
        layer_words(pen, shown, ix, layer, strong, solid, ink, cx);
    }
    let over = shown.over();
    if half == Half::Over {
        let ((x, y), (wide, down)) = (shown.middle(), shown.face());
        // The top face is a rhombus: a line has less room the further it is
        // from the middle.
        let room = 2. * wide * (1. - 17. / down) - 16.;
        pen.level(&shown.name, if shown.is_main() { 14.5 } else { 13. }, true, ink.text, (x, y - over - 9.), room, cx);
        pen.level(&shown.note, 11.5, false, if chosen { ink.text } else { ink.note }, (x, y - over + 9.), room, cx);
    }
}

/// A layer's name on the left face and its type on the right one; all in
/// `solid` on a solid row.
#[allow(clippy::too_many_arguments)]
fn layer_words(pen: &mut Pen, shown: &Block, ix: usize, layer: &Layer, strong: f32, solid: Option<Hsla>, ink: &Ink, cx: &mut App) {
    let ((x, y), (wide, down)) = (shown.middle(), shown.face());
    let middle = shown.top_of(ix) - LAYER / 2.;
    let color = |at_rest: Hsla| solid.unwrap_or(at_rest).opacity(strong);
    let on_left = |along: f32| (x - wide + along, y + along * LEAN - middle);
    if let Some(mark) = layer.mark {
        let (mark, hue) = match mark {
            Mark::Primary => ("PK", ink.primary_key),
            Mark::Foreign => ("FK", ink.foreign_key),
        };
        let hue = if layer.striped { ink.on_striped(hue) } else { hue };
        pen.along(&mark.into(), 8.5, color(hue), on_left(9.), LEAN, 20., cx);
    }
    let name = if layer.words { ink.muted } else { ink.text };
    // Room for the marks only in a block that has some.
    let indent = if shown.layers.iter().any(|l| l.mark.is_some()) { 27. } else { 10. };
    pen.along(&layer.left, 12.5, color(name), on_left(indent), LEAN, wide - indent - 3., cx);
    // From the front edge up to the outer one.
    let types = if layer.words { ink.muted } else { ink.types };
    pen.along(&layer.right, 11.5, color(types), (x + 12., y + down - 12. * LEAN - middle), -LEAN, wide - 12. - 8., cx);
}

/// The column under the pointer: over everything, the brightest row there is.
fn lit_row(pen: &mut Pen, shown: &Block, ix: usize, ink: &Ink, cx: &mut App) {
    solid_row(pen, shown, ix, ink.pointed(), ink);
    if pen.words {
        layer_words(pen, shown, ix, &shown.layers[ix], 1., Some(ink.on_accent), ink, cx);
        pen.paint_written();
    }
}

/// How far the columns are scrolled, at the right face's outer edge.
fn scroll_thumb(pen: &mut Pen, main: &Block, (from, to): (f32, f32), hot: bool, ink: &Ink) {
    let ((x, y), (wide, down)) = (main.middle(), main.face());
    // Between the words over the columns and the words under them.
    let top = main.over() - LAYER;
    let tall = top + main.under() - LAYER;
    let long = (tall * (to - from)).max(18.);
    let start = if to - from < 1. { (tall - long) * from / (1. - (to - from)) } else { 0. };
    // Inside the round corner.
    let across = wide - 15.;
    let at = pen.place(x + across, y + down - across * LEAN - top + start);
    let size = size(px(3. * pen.scale), px(long * pen.scale));
    let color = if hot { ink.ring } else { ink.muted.opacity(0.6) };
    // Told from a solid row under it by a rim in the seams' colour.
    let rim = Bounds::new(at, size).dilate(px(pen.scale));
    pen.window.paint_quad(fill(rim, ink.seam).corner_radii(px(2.5 * pen.scale)));
    pen.window.paint_quad(fill(Bounds::new(at, size), color).corner_radii(px(1.5 * pen.scale)));
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::ThemeMode;

    use super::*;

    /// The small words reach 4.5 to 1 on the face they are on, over the plane
    /// and under it, in both themes.
    #[gpui_kit::test]
    fn small_words_read_on_every_face(cx: &mut TestAppContext) {
        fn luminance(c: Hsla) -> f32 {
            let c = c.to_rgb();
            let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        }
        let contrast = |a: Hsla, b: Hsla| (luminance(a).max(luminance(b)) + 0.05) / (luminance(a).min(luminance(b)) + 0.05);
        crate::system::harness::setup(cx);
        cx.update(|cx| {
            for (mode, called) in [(ThemeMode::Dark, "dark"), (ThemeMode::Light, "light")] {
                Theme::change(mode, None, cx);
                let ink = Ink::new(cx.theme());
                let plain = [("types", ink.types), ("words", ink.muted)];
                // A mark stands only on the left face.
                let striped_left = [("words", ink.muted), ("PK", ink.on_striped(ink.primary_key)), ("FK", ink.on_striped(ink.foreign_key))];
                let striped_right = [("types", ink.types)];
                let (faces, tied, pointed, striped) = (ink.faces, ink.tied(), ink.pointed(), ink.striped(ink.faces));
                let sides = [
                    ("left", faces.left, striped.left, tied.0, pointed.0),
                    ("right", faces.right, striped.right, tied.1, pointed.1),
                ];
                for (side, face, stripe, tie, lit) in sides {
                    // Told apart at a glance, a stripe quietly, a tie plainly.
                    // By day the accent is a light green, so a tie stands
                    // off the paper less than it does by night.
                    let said = format!("{called} {side}");
                    assert!(contrast(face, stripe) >= 1.15, "{said}: a stripe has {}", contrast(face, stripe));
                    let plainly = if called == "dark" { 2.5 } else { 2.0 };
                    for (what, row) in [("a plain row", face), ("a stripe", stripe)] {
                        assert!(contrast(tie, row) >= plainly, "{said}: a tie has {} from {what}", contrast(tie, row));
                    }
                    // Of the two the row under the pointer is the brighter.
                    let (step, from_ground) = (contrast(lit, tie), (contrast(lit, ink.ground), contrast(tie, ink.ground)));
                    assert!(step >= 1.2 && from_ground.0 > from_ground.1, "{said}: a step of {step}, {from_ground:?} from the ground");
                    // Solid rows are the same over the plane and under it.
                    for (what, row) in [("a tie", tie), ("the row under the pointer", lit)] {
                        let words = contrast(ink.on_accent, row);
                        assert!(words >= 4.5, "{said}: words on {what} have {words}");
                    }
                }
                for (table, note, top) in [("a table", ink.note, faces.top), ("the chosen one", ink.text, ink.chosen())] {
                    let note = contrast(note, top);
                    assert!(note >= 4.5, "{called} {table}: the note has {note}");
                }
                let rows = [("left", faces.left, &plain[..]), ("right", faces.right, &plain[..])];
                let stripes = [("striped left", striped.left, &striped_left[..]), ("striped right", striped.right, &striped_right[..])];
                for (side, face, words) in rows.into_iter().chain(stripes) {
                    let under = with(face, ink.ground, WASH);
                    for (what, color) in words.iter().copied() {
                        let (over, under) = (contrast(color, face), contrast(with(under, color, UNDER), under));
                        assert!(over >= 4.5 && under >= 4.5, "{called} {side}: {what} have {over} over the plane, {under} under it");
                    }
                }
            }
        });
    }
}
