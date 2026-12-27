//! Words on a sloping face, truly sheared: upright strokes stay upright and
//! the line follows the face. The text system paints letters straight only, so
//! these are laid out and drawn from the outlines of Jnana's own Inter, and
//! the text system has no part in it: no font lookup, no glyph ids of a
//! platform, the same letters everywhere.
//!
//! Each letter is read from the font once and kept in the font's own units:
//! any place and any zoom only moves and scales its points, so a map that is
//! dragged reads no font.
//!
//! Not here: where a line goes and how wide it may be, and words this font
//! has no letters for, which are painted level (`paint`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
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

/// A point of an outline, in font units, up from the baseline.
type At = (f32, f32);

enum Stroke {
    Move(At),
    Line(At),
    /// Control, end.
    Quad(At, At),
    Cubic(At, At, At),
    Close,
}

struct Letter {
    /// How far the next letter is, in font units.
    advance: f32,
    strokes: Vec<Stroke>,
}

impl OutlineBuilder for Letter {
    fn move_to(&mut self, x: f32, y: f32) {
        self.strokes.push(Stroke::Move((x, y)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.strokes.push(Stroke::Line((x, y)));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.strokes.push(Stroke::Quad((x1, y1), (x, y)));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.strokes.push(Stroke::Cubic((x1, y1), (x2, y2), (x, y)));
    }

    fn close(&mut self) {
        self.strokes.push(Stroke::Close);
    }
}

/// `c` in the font, `None` where it has none.
fn letter(c: char) -> Option<Rc<Letter>> {
    thread_local! {
        /// At most the letters Inter has, and those asked for that it hasn't.
        static LETTERS: RefCell<HashMap<char, Option<Rc<Letter>>>> = RefCell::default();
    }
    LETTERS.with_borrow_mut(|letters| {
        letters
            .entry(c)
            .or_insert_with(|| {
                let face = face()?;
                let glyph = face.glyph_index(c)?;
                let mut letter = Letter { advance: face.glyph_hor_advance(glyph).unwrap_or(0).into(), strokes: Vec::new() };
                // A space has no outline.
                _ = face.outline_glyph(glyph, &mut letter);
                Some(Rc::new(letter))
            })
            .clone()
    })
}

/// A font unit at `size`.
fn unit(size: f32) -> f32 {
    face().map_or(0., |face| size / f32::from(face.units_per_em()))
}

fn advance(c: char) -> f32 {
    letter(c).map_or(0., |letter| letter.advance)
}

/// Whether every letter of `text` can be drawn here.
pub(super) fn can_draw(text: &str) -> bool {
    text.chars().all(|c| letter(c).is_some())
}

/// How much smaller than its neighbours a line may be before it is cut
/// instead: "customer_id" is worth more whole than large.
const SMALLEST: f32 = 0.86;

/// `text` and the size it fits `room` at: a little smaller where that is
/// enough, else its beginning and "…".
pub(super) fn fit(text: &str, size: f32, room: f32) -> (String, f32) {
    let unit = unit(size);
    let whole = text.chars().map(advance).sum::<f32>() * unit;
    if whole * SMALLEST <= room {
        return (text.to_string(), size * (room / whole.max(1.)).min(1.));
    }
    let mut left = room - advance('…') * unit;
    let kept: String = text
        .chars()
        .take_while(|c| {
            left -= advance(*c) * unit;
            left >= 0.
        })
        .collect();
    (format!("{}…", kept.trim_end()), size)
}

/// Draws `text`, the middle of its left end at `start`, going down by `lean`
/// for each pixel to the right. One path for the whole line.
pub(super) fn draw(text: &str, size: f32, start: Point<Pixels>, lean: f32, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: FillRule::NonZero }));
    let (unit, down) = (unit(size), size * TO_BASELINE);
    let mut along = 0.;
    for letter in text.chars().filter_map(letter) {
        let at = |(x, y): At| {
            let x = (along + x) * unit;
            point(start.x + px(x), start.y + px(down + x * lean - y * unit))
        };
        for stroke in &letter.strokes {
            match *stroke {
                Stroke::Move(to) => path.move_to(at(to)),
                Stroke::Line(to) => path.line_to(at(to)),
                Stroke::Quad(control, to) => path.curve_to(at(to), at(control)),
                Stroke::Cubic(first, second, to) => path.cubic_bezier_to(at(to), at(first), at(second)),
                Stroke::Close => path.close(),
            }
        }
        along += letter.advance;
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
