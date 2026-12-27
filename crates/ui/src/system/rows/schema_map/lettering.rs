//! A line of words on a sloping face, truly sheared: upright strokes stay
//! upright and the line follows the face. GPUI paints letters straight only,
//! so the outlines of Jnana's embedded fonts are painted as one path for each
//! line. A letter those fonts lack is painted straight, at its place on the
//! slope.
//!
//! Not here: how wide a line may be and where it goes (`paint`).

use std::sync::OnceLock;

use gpui_kit::{FillOptions, FillRule, Font, FontWeight, Hsla, PathBuilder, PathStyle, Pixels, Point, ShapedLine, Window, font, point, px};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

/// One embedded font, with its outlines when it has them.
pub(super) struct Letters {
    pub font: Font,
    face: Option<&'static Face<'static>>,
}

impl Letters {
    /// The medium weight of `family`: outlines come out a little lighter than
    /// the system draws the same letters.
    pub fn of(family: &str) -> Self {
        static FACES: OnceLock<[Option<Face<'static>>; 2]> = OnceLock::new();
        let faces = FACES.get_or_init(|| ["Inter", "JetBrains Mono"].map(|name| crate::theme::medium_font(name).and_then(|bytes| Face::parse(bytes, 0).ok())));
        let face = match family {
            "Inter" => faces[0].as_ref(),
            "JetBrains Mono" => faces[1].as_ref(),
            _ => None,
        };
        let mut font = font(family.to_string());
        font.weight = FontWeight::MEDIUM;
        Self { font, face }
    }

    /// Paints `line`, shaped with this font, its first letter's baseline at
    /// `start`, going down by `lean` for each pixel to the right.
    pub fn paint_along(&self, line: &ShapedLine, start: Point<Pixels>, lean: f32, color: Hsla, window: &mut Window) {
        let own = window.text_system().resolve_font(&self.font);
        let size = line.font_size;
        let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: FillRule::NonZero }));
        for run in &line.runs {
            let face = self.face.filter(|_| run.font_id == own);
            for glyph in &run.glyphs {
                let along = f32::from(glyph.position.x);
                if let Some(face) = face {
                    let scale = f32::from(size) / f32::from(face.units_per_em());
                    // A space has no outline: nothing is drawn.
                    _ = face.outline_glyph(GlyphId(glyph.id.0 as u16), &mut Sheared { path: &mut path, start, along, scale, lean });
                } else {
                    let at = point(start.x + px(along), start.y + px(along * lean));
                    _ = match glyph.is_emoji {
                        true => window.paint_emoji(at, run.font_id, glyph.id, size),
                        false => window.paint_glyph(at, run.font_id, glyph.id, size, color),
                    };
                }
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// Puts a letter's outline into the line's path, on the slope.
struct Sheared<'a> {
    path: &'a mut PathBuilder,
    start: Point<Pixels>,
    along: f32,
    scale: f32,
    lean: f32,
}

impl Sheared<'_> {
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        let x = self.along + x * self.scale;
        point(self.start.x + px(x), self.start.y + px(x * self.lean - y * self.scale))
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
