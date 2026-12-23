//! The Jnana mark, drawn as vector paths: three table rows stacked into an
//! isometric cube, the middle row stopping at half its length with the part the
//! query found lit. The geometry is the approved one (see `brand/source/build.py`
//! and `docs/DESIGN.md`, "Brand mark and loading animation"); it is never
//! redrawn or re-proportioned for small sizes.
//!
//! `BrandMark::loading` animates it: the lit part travels around the cube along
//! the middle row, one turn per two seconds. Repeating animations render their
//! start state when the platform asks for reduced motion, and the start state
//! is the static mark.
//!
//! Two other ways of showing it (board "rail-mark", phase 28): `tiled`, on the
//! app icon's rounded square, and `shaded`, its three faces in three tones.
//!
//! Not here: the splash or About screens that place it (the app), or the app
//! icon files (`brand/`).

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Colorize as _};
use gpui_kit::{
    Animation, AnimationExt as _, App, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, canvas, div, point, px,
};

const COS30: f32 = 0.866_025_4;
const ROW: f32 = 0.30;
const GAP: f32 = 0.05;
/// Seam width relative to the cube's height (6 units on a 208-unit cube).
const SEAM: f32 = 6.0 / 208.0;
/// Length of the lit part along the middle row's band, in face widths.
const LIT_LEN: f32 = 1.5;
/// Band position of the lit part's tail in the static mark.
const REST: f32 = 0.5;
/// One turn of the loading animation.
pub const LOADING_TURN: Duration = Duration::from_secs(2);

/// The app icon's corner and glyph size, as parts of the tile's side
/// (`brand/source/build.py`, `mac_icon_a`).
const TILE_RADIUS: f32 = 185.0 / 824.0;
const TILE_GLYPH: f32 = 0.64;
/// The strength of the two dimmer faces of a shaded mark.
const SHADE_MID: f32 = 0.72;
const SHADE_LOW: f32 = 0.48;

/// What a face of the drawing is: which side of the cube, or the found part.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Top,
    Left,
    Right,
    Lit,
}

/// The colour of each part.
#[derive(Clone, Copy)]
struct Paint {
    top: Hsla,
    left: Hsla,
    right: Hsla,
    lit: Hsla,
}

impl Paint {
    fn flat(ink: Hsla, lit: Hsla) -> Self {
        Self { top: ink, left: ink, right: ink, lit }
    }

    fn of(&self, part: Part) -> Hsla {
        match part {
            Part::Top => self.top,
            Part::Left => self.left,
            Part::Right => self.right,
            Part::Lit => self.lit,
        }
    }
}

type Pt = (f32, f32);

/// Isometric projection; the cube spans 2 units of height, centred on 0.
fn project(x: f32, y: f32, z: f32) -> Pt {
    ((x - y) * COS30, (x + y) * 0.5 - z)
}

/// The middle row's band: positions 0..1 on the front-left face (y = 1, x = s),
/// 1..2 on the front-right face (x = 1, y = 2 - s); 2..4 are behind the cube.
fn band_point(s: f32, z: f32) -> Pt {
    if s <= 1.0 { project(s, 1.0, z) } else { project(1.0, 2.0 - s, z) }
}

/// Lit intervals on the visible band [0, 2] for a tail at `tail` (mod 4).
fn lit_intervals(tail: f32) -> Vec<(f32, f32)> {
    let tail = tail.rem_euclid(4.0);
    [-4.0, 0.0, 4.0]
        .iter()
        .filter_map(|shift| {
            let (lo, hi) = ((tail + shift).max(0.0), (tail + shift + LIT_LEN).min(2.0));
            (hi > lo).then_some((lo, hi))
        })
        .collect()
}

/// Every visible face of the mark, in unit coordinates, with the lit part's
/// tail at band position `tail` (`REST` is the static mark).
fn faces(tail: f32) -> Vec<(Vec<Pt>, Part)> {
    let mut out = vec![(vec![project(0., 0., 1.), project(1., 0., 1.), project(1., 1., 1.), project(0., 1., 1.)], Part::Top)];
    for k in [0usize, 2] {
        let z0 = k as f32 * (ROW + GAP);
        let z1 = z0 + ROW;
        out.push((vec![project(0., 1., z0), project(1., 1., z0), project(1., 1., z1), project(0., 1., z1)], Part::Left));
        out.push((vec![project(1., 0., z0), project(1., 1., z0), project(1., 1., z1), project(1., 0., z1)], Part::Right));
    }
    let (z0, z1) = (ROW + GAP, 2.0 * ROW + GAP);
    let lit = lit_intervals(tail);
    for (f0, f1) in [(0.0_f32, 1.0_f32), (1.0, 2.0)] {
        let mut cuts = vec![f0, f1];
        for &(lo, hi) in &lit {
            cuts.push(lo.clamp(f0, f1));
            cuts.push(hi.clamp(f0, f1));
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup();
        for w in cuts.windows(2) {
            let (s0, s1) = (w[0], w[1]);
            if s1 - s0 <= 1e-6 {
                continue;
            }
            let mid = (s0 + s1) / 2.0;
            let side = if mid <= 1.0 { Part::Left } else { Part::Right };
            let part = if lit.iter().any(|&(lo, hi)| lo <= mid && mid <= hi) { Part::Lit } else { side };
            out.push((vec![band_point(s0, z0), band_point(s1, z0), band_point(s1, z1), band_point(s0, z1)], part));
        }
    }
    out
}

/// Offsets a convex polygon inward by `d`.
fn inset(poly: &[Pt], d: f32) -> Vec<Pt> {
    let n = poly.len();
    let area: f32 = (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum();
    let s = if area > 0.0 { 1.0 } else { -1.0 };
    let lines: Vec<(Pt, Pt)> = (0..n)
        .map(|i| {
            let ((x1, y1), (x2, y2)) = (poly[i], poly[(i + 1) % n]);
            let (dx, dy) = (x2 - x1, y2 - y1);
            let len = (dx * dx + dy * dy).sqrt();
            ((x1 - dy / len * s * d, y1 + dx / len * s * d), (dx, dy))
        })
        .collect();
    (0..n)
        .map(|i| {
            let ((p, r), (q, t)) = (lines[(i + n - 1) % n], lines[i]);
            let den = r.0 * t.1 - r.1 * t.0;
            let u = ((q.0 - p.0) * t.1 - (q.1 - p.1) * t.0) / den;
            (p.0 + r.0 * u, p.1 + r.1 * u)
        })
        .collect()
}

/// Paths in pixels for a mark of cube height `h`, centred in a `h·cos30 × h` box at `origin`.
fn paint_mark(origin: gpui_kit::Point<Pixels>, h: f32, tail: f32, paint: Paint, window: &mut Window) {
    let k = h / 2.0;
    let (cx, cy) = (h * COS30 / 2.0, h / 2.0);
    let seam = SEAM * h;
    for (poly, part) in faces(tail) {
        // A piece narrower than about a seam is not drawn (it would be a sliver).
        let xs: Vec<f32> = poly.iter().map(|p| p.0 * k).collect();
        let width = xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min);
        if width < seam * 1.2 {
            continue;
        }
        let pts: Vec<_> = inset(&poly.iter().map(|&(x, y)| (cx + x * k, cy + y * k)).collect::<Vec<_>>(), seam / 2.0)
            .into_iter()
            .map(|(x, y)| point(origin.x + px(x), origin.y + px(y)))
            .collect();
        let mut path = PathBuilder::fill();
        path.add_polygon(&pts, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, paint.of(part));
        }
    }
}

/// The Jnana mark in the theme's ink and primary (lapis), sized by cube height.
#[derive(IntoElement)]
pub struct BrandMark {
    id: ElementId,
    height: Pixels,
    loading: bool,
    ink: Option<Hsla>,
    tiled: bool,
    shaded: bool,
}

impl BrandMark {
    pub fn new(id: impl Into<ElementId>, height: Pixels) -> Self {
        Self { id: id.into(), height, loading: false, ink: None, tiled: false, shaded: false }
    }

    /// On the app icon's rounded square, `height` its side: an ink tile on a
    /// light theme, a paper one on a dark theme, so it stands out in both.
    pub fn tiled(mut self) -> Self {
        self.tiled = true;
        self
    }

    /// The top, left and right faces in three tones, lit from above, so it
    /// reads as a cube. The found part keeps its one colour.
    pub fn shaded(mut self) -> Self {
        self.shaded = true;
        self
    }

    /// The rows' colour instead of `foreground` (phase 21, decision 13:
    /// muted at rest at the rail's foot, ink on hover). The blue strip stays
    /// full lapis.
    pub fn ink(mut self, ink: Hsla) -> Self {
        self.ink = Some(ink);
        self
    }

    /// Animate it: the found part circles the cube.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    fn canvas(height: Pixels, tail: f32, paint: Paint) -> impl IntoElement {
        let h = f32::from(height);
        canvas(|_, _, _| (), move |bounds, _, window, _| paint_mark(bounds.origin, h, tail, paint, window)).size_full()
    }

    fn paint(&self, cx: &App) -> Paint {
        let theme = cx.theme();
        let ink = self.ink.unwrap_or(if self.tiled { theme.background } else { theme.foreground });
        // On the tile the lapis is mixed towards the page, or it would sink
        // into the tile.
        let lit = if self.tiled { theme.primary.mix_oklab(theme.background, 0.55) } else { theme.primary };
        if !self.shaded {
            return Paint::flat(ink, lit);
        }
        // Light falls from above: the top is the lightest tone on both themes.
        let (mid, low) = (ink.opacity(SHADE_MID), ink.opacity(SHADE_LOW));
        if theme.mode.is_dark() {
            Paint { top: ink, left: mid, right: low, lit }
        } else {
            Paint { top: low, left: mid, right: ink, lit }
        }
    }
}

impl RenderOnce for BrandMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let paint = self.paint(cx);
        let h = if self.tiled { self.height * TILE_GLYPH } else { self.height };
        let glyph_id = ElementId::from(SharedString::from(format!("{}-glyph", self.id)));
        let glyph = div().id(glyph_id).test_support().flex_none().w(h * COS30).h(h);
        let glyph = if self.loading {
            glyph
                .with_animation(self.id.clone(), Animation::new(LOADING_TURN).repeat(), move |el, t| {
                    el.child(Self::canvas(h, REST + 4.0 * t, paint))
                })
                .into_any_element()
        } else {
            glyph.child(Self::canvas(h, REST, paint)).into_any_element()
        };
        let frame = div().id(self.id).test_support().flex().flex_none().items_center().justify_center();
        if self.tiled {
            let side = self.height;
            frame.size(side).rounded(side * TILE_RADIUS).bg(cx.theme().foreground).child(glyph)
        } else {
            frame.w(h * COS30).h(h).child(glyph)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_pose_is_the_static_mark() {
        // Static mark: top + two full rows (2 faces each) + middle row as
        // ink half, lit half and lit right face.
        let f = faces(REST);
        assert_eq!(f.len(), 1 + 4 + 3);
        assert_eq!(f.iter().filter(|(_, p)| *p == Part::Lit).count(), 2);
    }

    #[test]
    fn the_found_part_goes_behind_the_cube_and_comes_back() {
        // Tail at 2.2: the whole lit part is behind (2.2..3.7).
        assert!(faces(2.2).iter().all(|(_, p)| *p != Part::Lit));
        // Tail at 3.5: it wraps round to the front-left face (0..1).
        assert!(faces(3.5).iter().any(|(_, p)| *p == Part::Lit));
        // A full turn returns to the rest pose.
        assert_eq!(lit_intervals(REST), lit_intervals(REST + 4.0));
    }

    #[gpui_kit::test]
    fn the_tile_is_square_with_the_glyph_in_its_middle_and_shading_keeps_the_shape(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let window = crate::system::harness::mount(cx, |_, _| {
            div()
                .child(BrandMark::new("bare", px(20.)))
                .child(BrandMark::new("shaded", px(20.)).shaded())
                .child(BrandMark::new("tile", px(32.)).tiled())
                .into_any_element()
        });
        crate::system::harness::look(cx, window, |window, _| {
            let (bare, shaded, tile) = (window.find("bare").bounds(), window.find("shaded").bounds(), window.find("tile").bounds());
            assert_eq!(bare.size, shaded.size);
            assert!(bare.size.width < bare.size.height, "a cube seen from a corner is taller than wide");
            assert_eq!((tile.size.width, tile.size.height), (px(32.), px(32.)));
            let glyph = window.find("tile-glyph").bounds();
            assert!((glyph.center().x - tile.center().x).abs() <= px(0.5) && (glyph.center().y - tile.center().y).abs() <= px(0.5));
        });
    }
}
