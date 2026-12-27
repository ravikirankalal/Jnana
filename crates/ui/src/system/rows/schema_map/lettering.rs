//! Words on a sloping face, truly sheared: upright strokes stay upright and
//! the line follows the face. The text system paints letters straight only, so
//! these are laid out and drawn from the outlines of Jnana's own Inter, and
//! the text system has no part in it: no font lookup, no glyph ids of a
//! platform, the same letters everywhere.
//!
//! Not here: where a line goes and how wide it may be, and words this font
//! has no letters for, which are painted level (`paint`).

use std::sync::OnceLock;

use gpui_kit::{FillOptions, FillRule, Hsla, PathBuilder, PathStyle, Pixels, Point, Window, point, px};
use ttf_parser::{Face, OutlineBuilder};

/// From a line's middle down to its baseline, as a share of its size: half
/// the height of Inter's capitals.
const TO_BASELINE: f32 = 0.364;

/// Inter Medium: outlines come out a little lighter than the text system's
/// letters, so this stands beside its regular weight.
fn face() -> Option<&'static Face<'static>> {
    static FACE: OnceLock<Option<Face<'static>>> = OnceLock::new();
    FACE.get_or_init(|| Face::parse(crate::theme::INTER_MEDIUM, 0).ok()).as_ref()
}

/// Whether every letter of `text` can be drawn here.
pub(super) fn can_draw(text: &str) -> bool {
    face().is_some_and(|face| text.chars().all(|c| face.glyph_index(c).is_some()))
}

fn advance(face: &Face, c: char, size: f32) -> f32 {
    let units = face.glyph_index(c).and_then(|glyph| face.glyph_hor_advance(glyph)).unwrap_or(0);
    f32::from(units) * size / f32::from(face.units_per_em())
}

/// How much smaller than its neighbours a line may be before it is cut
/// instead: "customer_id" is worth more whole than large.
const SMALLEST: f32 = 0.86;

/// `text` and the size it fits `room` at: a little smaller where that is
/// enough, else its beginning and "…".
pub(super) fn fit(text: &str, size: f32, room: f32) -> (String, f32) {
    let Some(face) = face() else { return (text.to_string(), size) };
    let wide = |text: &str| text.chars().map(|c| advance(face, c, size)).sum::<f32>();
    let whole = wide(text);
    if whole * SMALLEST <= room {
        return (text.to_string(), size * (room / whole.max(1.)).min(1.));
    }
    let mut left = room - wide("…");
    let kept: String = text
        .chars()
        .take_while(|c| {
            left -= advance(face, *c, size);
            left >= 0.
        })
        .collect();
    (format!("{}…", kept.trim_end()), size)
}

/// Draws `text`, the middle of its left end at `start`, going down by `lean`
/// for each pixel to the right. One path for the whole line.
pub(super) fn draw(text: &str, size: f32, start: Point<Pixels>, lean: f32, color: Hsla, window: &mut Window) {
    let Some(face) = face() else { return };
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: FillRule::NonZero }));
    let scale = size / f32::from(face.units_per_em());
    let mut along = 0.;
    for c in text.chars() {
        if let Some(glyph) = face.glyph_index(c) {
            // A space has no outline.
            _ = face.outline_glyph(glyph, &mut Sheared { path: &mut path, start, along, scale, lean, down: size * TO_BASELINE });
        }
        along += advance(face, c, size);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Puts a letter's outline into the line's path, on the slope.
struct Sheared<'a> {
    path: &'a mut PathBuilder,
    start: Point<Pixels>,
    along: f32,
    scale: f32,
    lean: f32,
    down: f32,
}

impl Sheared<'_> {
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        let x = self.along + x * self.scale;
        point(self.start.x + px(x), self.start.y + px(self.down + x * self.lean - y * self.scale))
    }
}

impl OutlineBuilder for Sheared<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let to = self.at(x, y);
        self.path.move_to(to);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.at(x, y);
        self.path.line_to(to);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (control, to) = (self.at(x1, y1), self.at(x, y));
        self.path.curve_to(to, control);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (first, second, to) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_bezier_to(to, first, second);
    }

    fn close(&mut self) {
        self.path.close();
    }
}
