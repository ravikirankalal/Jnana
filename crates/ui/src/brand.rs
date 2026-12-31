//! The Jnana mark: an isometric cube of three whole faces, its left face split
//! into two columns, the right column and the right face lit: the column a
//! query selected, and read as one shape, a J. The geometry is the approved one
//! (see `brand/source/build.py` and `docs/DESIGN.md`, "Brand mark and loading
//! animation"); it is never redrawn or re-proportioned for small sizes.
//!
//! At rest it is two SVG layers, the cube and the selected column (the paths
//! of `brand/logo/jnana-mark.svg`, `assets/brand/`, written by the brand
//! build), each rasterized by GPUI at twice the size and tinted.
//! `BrandMark::loading` draws it as vector paths instead (the wide-lined
//! drawings from `mark_travel.rs`), so the lit part can travel around the
//! cube's sides, one turn per two seconds. Repeating animations render their
//! start state when the platform asks for reduced motion, and the start state
//! is the mark at rest.
//!
//! Not here: the splash or About screens that place it (the app), or the app
//! icon files (`brand/`).

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Colorize as _};
use gpui_kit::{
    Animation, AnimationExt as _, App, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, canvas, div, point, px, svg,
};

const COS30: f32 = 0.866_025_4;
/// Seam width relative to the cube's height (6 units on a 208-unit cube).
const SEAM: f32 = 6.0 / 208.0;
/// Length of the lit part along the sides' band, in face widths.
const LIT_LEN: f32 = 1.5;
/// Band position of the lit part's tail in the static mark.
const REST: f32 = 0.5;
/// One turn of the loading animation.
pub const LOADING_TURN: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Ink,
    Lit,
}

type Pt = (f32, f32);

/// Isometric projection; the cube spans 2 units of height, centred on 0.
fn project(x: f32, y: f32, z: f32) -> Pt {
    ((x - y) * COS30, (x + y) * 0.5 - z)
}

/// The sides' band: positions 0..1 on the front-left face (y = 1, x = s),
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
    let mut out = vec![(vec![project(0., 0., 1.), project(1., 0., 1.), project(1., 1., 1.), project(0., 1., 1.)], Part::Ink)];
    // The sides, full height: at rest the lit part's tail makes the split.
    let (z0, z1) = (0.0, 1.0);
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
            let part = if lit.iter().any(|&(lo, hi)| lo <= mid && mid <= hi) { Part::Lit } else { Part::Ink };
            out.push((vec![band_point(s0, z0), band_point(s1, z0), band_point(s1, z1), band_point(s0, z1)], part));
        }
    }
    out
}

/// Offsets a convex polygon inward by `d`.
pub(crate) fn inset(poly: &[Pt], d: f32) -> Vec<Pt> {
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
fn paint_mark(origin: gpui_kit::Point<Pixels>, h: f32, tail: f32, ink: Hsla, lit: Hsla, window: &mut Window) {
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
            window.paint_path(path, if part == Part::Lit { lit } else { ink });
        }
    }
}

/// How wide the mark's lines are. The brand's drawing has every line 6 wide
/// on a 208 cube; the rail's are 10.5 wide, so they hold at 28 px (board
/// "rail-mark"). `Wide` and `Even` differed while the mark had rows; they are
/// one drawing now.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MarkLines {
    /// The brand file's drawing.
    #[default]
    Brand,
    /// Every line 10.5 wide, centred on the cube's edges and the split.
    Wide,
    /// The same drawing as `Wide`.
    Even,
}

impl MarkLines {
    /// The ink layer and the lit layer.
    fn assets(self) -> (&'static str, &'static str) {
        match self {
            Self::Brand => ("brand/mark-ink.svg", "brand/mark-lit.svg"),
            Self::Wide => ("brand/mark-wide-ink.svg", "brand/mark-wide-lit.svg"),
            Self::Even => ("brand/mark-even-ink.svg", "brand/mark-even-lit.svg"),
        }
    }
}

/// How strong the mark's two colours are. The softer ones dull the cube's
/// ink toward the rail behind it and ease the selected column the other way, so
/// the two stay apart. The app's rail uses `Soft` (board "rail-mark").
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MarkShade {
    /// The theme's ink and primary.
    #[default]
    Full,
    Soft,
    Softer,
}

impl MarkShade {
    /// The cube's ink and the selected column, in the current theme.
    pub fn colours(self, cx: &App) -> (Hsla, Hsla) {
        let theme = cx.theme();
        // How much of each token is kept over the rail's colour.
        let (ink, lit) = match self {
            Self::Full => return (theme.foreground, theme.primary),
            Self::Soft => (0.85, 0.80),
            Self::Softer => (0.72, if theme.is_dark() { 0.70 } else { 0.75 }),
        };
        (theme.foreground.mix_oklab(theme.sidebar, ink), theme.primary.mix_oklab(theme.sidebar, lit))
    }
}

/// The Jnana mark in the theme's ink and primary (the accent), sized by cube height.
#[derive(IntoElement)]
pub struct BrandMark {
    id: ElementId,
    height: Pixels,
    loading: bool,
    ink: Option<Hsla>,
    lines: MarkLines,
    held: Option<f32>,
    shade: MarkShade,
}

/// A wide-lined drawing painted as paths, `turn` of the way round.
fn travelling(lines: MarkLines, turn: f32, ink: Hsla, lit: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = f32::from(bounds.size.height) / 208.;
            for (face, is_lit) in crate::mark_faces(lines, turn) {
                let points: Vec<_> =
                    face.iter().map(|&(x, y)| point(bounds.origin.x + px((x - 37.933) * scale), bounds.origin.y + px((y - 24.) * scale))).collect();
                let mut path = PathBuilder::fill();
                path.add_polygon(&points, true);
                if let Ok(path) = path.build() {
                    window.paint_path(path, if is_lit { lit } else { ink });
                }
            }
        },
    )
    .size_full()
}

/// How often a turning mark redraws (the window with it: the animation
/// notifies the view the mark sits in).
const RUNNING_FPS: f32 = crate::system::ANIMATION_FPS;

impl BrandMark {
    pub fn new(id: impl Into<ElementId>, height: Pixels) -> Self {
        Self { id: id.into(), height, loading: false, ink: None, lines: MarkLines::Brand, held: None, shade: MarkShade::Full }
    }

    /// How strong its colours are.
    pub fn shade(mut self, shade: MarkShade) -> Self {
        self.shade = shade;
        self
    }

    /// The animation stopped `turn` of the way round (0 is rest), for a
    /// still picture of it. Wide-lined drawings only.
    pub fn held(mut self, turn: f32) -> Self {
        self.held = Some(turn);
        self
    }

    /// The width of its lines at rest (the animation is always the brand's).
    pub fn lines(mut self, lines: MarkLines) -> Self {
        self.lines = lines;
        self
    }

    /// The cube's colour instead of `foreground` (a muted mark). The
    /// selected column stays the full accent.
    pub fn ink(mut self, ink: Hsla) -> Self {
        self.ink = Some(ink);
        self
    }

    /// Animate it: the selected column circles the cube.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    fn canvas(height: Pixels, tail: f32, ink: Hsla, lit: Hsla) -> impl IntoElement {
        let h = f32::from(height);
        canvas(|_, _, _| (), move |bounds, _, window, _| paint_mark(bounds.origin, h, tail, ink, lit, window)).size_full()
    }
}

impl RenderOnce for BrandMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ink, lit) = self.shade.colours(cx);
        let ink = self.ink.unwrap_or(ink);
        let h = self.height;
        let id = self.id.clone();
        // Empty strips at the box's two sides: a test sees them vanish when a
        // parent cuts the sides off, which the box's own bounds don't show.
        let edge = |side: &str| div().id(ElementId::from(SharedString::from(format!("{id}-{side}-edge")))).test_support().absolute().top_0().bottom_0().w(px(1.));
        let frame = div()
            .id(self.id)
            .test_support()
            .flex_none()
            .relative()
            .w(h * COS30)
            .h(h)
            .child(edge("left").left_0())
            .child(edge("right").right_0());
        let lines = self.lines;
        if let Some(turn) = self.held.filter(|_| lines != MarkLines::Brand) {
            return frame.child(travelling(lines, turn, ink, lit)).into_any_element();
        }
        if self.loading && lines != MarkLines::Brand {
            // Fewer frames than the screen's: it runs as long as a query does.
            let animation = Animation::new(LOADING_TURN).repeat().with_max_fps(RUNNING_FPS);
            let turning = div().size_full().with_animation(id, animation, move |el, t| el.child(travelling(lines, t, ink, lit)));
            return frame.child(turning).into_any_element();
        }
        if self.loading {
            let turning = div().size_full().with_animation(id, Animation::new(LOADING_TURN).repeat().with_max_fps(RUNNING_FPS), move |el, t| {
                el.child(Self::canvas(h, REST + 4.0 * t, ink, lit))
            });
            return frame.child(turning).into_any_element();
        }
        // The two layers share their box, so they line up to the pixel.
        let layer = |part: &str, path: &'static str, color: Hsla| {
            let name = ElementId::from(SharedString::from(format!("{id}-{part}")));
            div().id(name).test_support().absolute().inset_0().child(svg().path(path).size_full().text_color(color))
        };
        let (ink_path, lit_path) = self.lines.assets();
        frame.child(layer("ink", ink_path, ink)).child(layer("lit", lit_path, lit)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_pose_is_the_static_mark() {
        // Static mark: the top, the left face as two columns (ink, lit) and
        // the lit right face.
        let f = faces(REST);
        assert_eq!(f.len(), 1 + 2 + 1);
        assert_eq!(f.iter().filter(|(_, p)| *p == Part::Lit).count(), 2);
    }

    #[test]
    fn the_found_part_goes_behind_the_cube_and_comes_back() {
        // Tail at 2.2: the whole lit part is behind (2.2..3.7).
        assert!(faces(2.2).iter().all(|(_, p)| *p == Part::Ink));
        // Tail at 3.5: it wraps round to the front-left face (0..1).
        assert!(faces(3.5).iter().any(|(_, p)| *p == Part::Lit));
        // A full turn returns to the rest pose.
        assert_eq!(lit_intervals(REST), lit_intervals(REST + 4.0));
    }

    /// Every line of a drawing measured from its asset files: for each pair of
    /// facing, parallel edges of two faces, the distance across.
    fn line_widths(layers: [&str; 2]) -> Vec<f32> {
        let mut faces: Vec<Vec<Pt>> = Vec::new();
        for path in layers {
            faces.extend(asset_faces(path));
        }
        let edges = |face: &[Pt]| (0..face.len()).map(|i| (face[i], face[(i + 1) % face.len()])).collect::<Vec<_>>();
        let mut widths = Vec::new();
        for (i, one) in faces.iter().enumerate() {
            for other in faces.iter().skip(i + 1) {
                for (a, b) in edges(one) {
                    let length = (b.0 - a.0).hypot(b.1 - a.1);
                    let (ux, uy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
                    for (c, d) in edges(other) {
                        let across = |p: Pt| (p.0 - a.0) * -uy + (p.1 - a.1) * ux;
                        let along = |p: Pt| (p.0 - a.0) * ux + (p.1 - a.1) * uy;
                        let parallel = (across(c) - across(d)).abs() < 0.1;
                        let overlap = along(c).max(along(d)).min(length) - along(c).min(along(d)).max(0.);
                        if parallel && overlap > 10. && across(c).abs() < 15. {
                            widths.push(across(c).abs());
                        }
                    }
                }
            }
        }
        widths
    }

    /// The faces of one asset file, in the drawing's own units.
    fn asset_faces(path: &str) -> Vec<Vec<Pt>> {
        use gpui_kit::AssetSource as _;
        let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
        std::str::from_utf8(&bytes)
            .expect("text")
            .split(" d=\"")
            .skip(1)
            .map(|d| {
                let d = d.split('"').next().expect("closed").trim_end_matches('Z');
                let numbers: Vec<f32> = d.split(['M', 'L', ' ']).filter_map(|n| n.parse().ok()).collect();
                numbers.chunks(2).map(|p| (p[0], p[1])).collect()
            })
            .collect()
    }

    /// Every drawing has one line width and three equal faces: the top's
    /// edge, the left side's top edge and its height (split or not) are one
    /// length, since every face gives up the same half line.
    #[test]
    fn every_drawing_has_three_equal_faces_and_one_line_width() {
        let length = |a: Pt, b: Pt| (b.0 - a.0).hypot(b.1 - a.1);
        for (lines, width) in [(MarkLines::Brand, 6.), (MarkLines::Wide, 10.5), (MarkLines::Even, 10.5)] {
            let (ink, lit) = lines.assets();
            let ink_faces = asset_faces(ink);
            // The ink file lists the top first, then the left column.
            let (top, column) = (&ink_faces[0], &ink_faces[1]);
            let right = asset_faces(lit).pop().expect("the right face");
            let edge = length(top[0], top[1]);
            let (side, height) = (length(right[0], right[1]), length(right[1], right[2]));
            eprintln!("{lines:?}: top edge {edge:.2}, right side {side:.2} x {height:.2}, column {:.2} high", length(column[1], column[2]));
            assert!((edge - side).abs() < 0.02 && (edge - height).abs() < 0.02, "{lines:?}: {edge} {side} {height}");
            let widths = line_widths([ink, lit]);
            // Under the top (two pieces on the left, one on the right), the
            // front edge and the split.
            assert_eq!(widths.len(), 5, "{lines:?}: {widths:?}");
            assert!(widths.iter().all(|w| (w - width).abs() < 0.02), "{lines:?}: {widths:?}");
        }
    }

    /// The two upright lines by the selected column (the split, and the front
    /// edge) are one width in the drawing, and at the rail's size at 2x (48
    /// device pixels wide) they cover the same pixels in the same shares.
    #[gpui_kit::test]
    fn the_two_upright_gaps_in_the_found_part_render_alike(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AssetSource as _;
        for lines in [MarkLines::Wide, MarkLines::Even] {
            // Ink and lit together: what is left uncovered is the gap.
            let layers = <[_; 2]>::from(lines.assets()).map(|path| {
                let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
                // gpui rasterizes at twice the device size and samples it down.
                let scale = 96. / (2. * 180.133);
                cx.update(|cx| cx.svg_renderer().render_single_frame(&bytes, scale)).expect("rasterizes")
            });
            let width = i32::from(layers[0].size(0).width) as usize;
            assert_eq!(width, 96, "{lines:?}");
            let alpha = |x: usize, y: usize| layers.iter().map(|l| l.as_bytes(0).expect("a frame")[(y * width + x) * 4 + 3] as u32).sum::<u32>().min(255);
            // How much of each of the 48 device pixels is gap, across a line
            // of the raster where both lines run between two faces.
            let gap = |columns: std::ops::Range<usize>, y: usize| {
                columns.map(|px| 1. - (alpha(px * 2, y) + alpha(px * 2 + 1, y) + alpha(px * 2, y + 1) + alpha(px * 2 + 1, y + 1)) as f32 / 1020.).collect::<Vec<_>>()
            };
            // Unit (x, y) to the raster: the split at x 82.97, the front at 128.
            let row = |y: f32| ((y - 24.) * 96. / 180.133) as usize / 2 * 2;
            let split = gap(9..16, row(152.));
            let front = gap(21..28, row(178.));
            let covered = |g: &[f32]| g.iter().sum::<f32>();
            eprintln!("{lines:?}: split {split:?} = {:.2} px; front {front:?} = {:.2} px", covered(&split), covered(&front));
            assert!((covered(&split) - covered(&front)).abs() < 0.05, "{lines:?}");
            assert!(split.iter().zip(&front).all(|(a, b)| (a - b).abs() < 0.05), "{lines:?}: {split:?} {front:?}");
        }
    }

    /// What the animation paints starts as the drawing at rest, face for
    /// face, and half a turn later the lit part is behind the cube.
    #[test]
    fn the_running_mark_starts_as_the_resting_one() {
        use gpui_kit::AssetSource as _;
        for lines in [MarkLines::Wide, MarkLines::Even] {
            let (ink, lit) = lines.assets();
            for (path, is_lit) in [(ink, false), (lit, true)] {
                let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
                let painted: Vec<_> = crate::mark_faces(lines, 0.).into_iter().filter(|f| f.1 == is_lit).map(|f| f.0).collect();
                let drawn: Vec<Vec<Pt>> = std::str::from_utf8(&bytes)
                    .expect("text")
                    .split(" d=\"")
                    .skip(1)
                    .map(|d| {
                        let d = d.split('"').next().expect("closed").trim_end_matches('Z');
                        let numbers: Vec<f32> = d.split(['M', 'L', ' ']).filter_map(|n| n.parse().ok()).collect();
                        numbers.chunks(2).map(|p| (p[0], p[1])).collect()
                    })
                    .collect();
                assert_eq!(painted.len(), drawn.len(), "{lines:?}");
                for face in drawn {
                    let same = |other: &Vec<Pt>| face.iter().all(|p| other.iter().any(|q| (p.0 - q.0).abs() < 0.05 && (p.1 - q.1).abs() < 0.05));
                    assert!(painted.iter().any(same), "{lines:?}: {face:?} not painted");
                }
            }
            assert!(crate::mark_faces(lines, 0.5).iter().all(|f| !f.1), "{lines:?}: behind the cube");
        }
    }

    /// In both themes the found part is painted opaque in the accent, and
    /// stands off the surfaces under it and off the ink beside it; round the
    /// turn it keeps its size except while it is behind the cube. The mark is
    /// a logo, so WCAG's 3:1 doesn't bind it: by day the emerald stands at
    /// about 2.6:1 on the rail.
    #[gpui_kit::test]
    fn the_found_part_stands_out_in_both_themes_all_round(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};

        fn luminance(c: Hsla) -> f32 {
            let c = c.to_rgb();
            let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        }
        let contrast = |a: Hsla, b: Hsla| (luminance(a).max(luminance(b)) + 0.05) / (luminance(a).min(luminance(b)) + 0.05);
        let hex = |c: Hsla| {
            let c = c.to_rgb();
            format!("#{:02X}{:02X}{:02X} a={}", (c.r * 255.).round() as u8, (c.g * 255.).round() as u8, (c.b * 255.).round() as u8, c.a)
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
        });
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                let theme = cx.theme();
                let (lit, ink, rail, page) = (theme.primary, theme.foreground, theme.sidebar, theme.background);
                let (on_rail, on_page, on_ink) = (contrast(lit, rail), contrast(lit, page), contrast(lit, ink));
                eprintln!("{mode:?}: lit {} ink {} rail {} page {}; lit:rail {on_rail:.2} lit:page {on_page:.2} lit:ink {on_ink:.2}", hex(lit), hex(ink), hex(rail), hex(page));
                assert!(lit.a == 1. && ink.a == 1., "{mode:?}");
                let off = if theme.is_dark() { 3. } else { 2.5 };
                assert!(on_rail >= off && on_page >= off && on_ink >= 2., "{mode:?}: {on_rail} {on_page} {on_ink}");
            });
        }
        // The lit area in device pixels at the rail's size at 2x (48 wide).
        let device = (48.0_f32 / 180.133).powi(2);
        let area = |p: &[Pt]| (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f32>().abs() / 2.;
        for lines in [MarkLines::Wide, MarkLines::Even] {
            let lit: Vec<f32> = (0..64)
                .map(|n| crate::mark_faces(lines, n as f32 / 64.).iter().filter(|f| f.1).map(|f| area(&f.0)).sum::<f32>() * device)
                .collect();
            let shown = lit.iter().filter(|a| **a >= lit[0] * 0.25).count();
            eprintln!("{lines:?}: lit at rest {:.0} px^2, most {:.0}; at least a quarter of rest for {shown}/64 of the turn; {:?}", lit[0], lit.iter().copied().fold(0., f32::max), lit.iter().step_by(4).map(|a| a.round()).collect::<Vec<_>>());
            let gone = lit.iter().filter(|a| **a < 1.).count();
            eprintln!("{lines:?}: nothing lit for {gone}/64 of the turn");
            assert!(lit[0] > 180. && gone <= 15, "{lines:?}: {} {gone}", lit[0]);
        }
    }

    /// Each softer shade dulls the ink on the rail while the found part stays
    /// seen against it (a logo: under 3:1 by day); "Soft" keeps it well apart
    /// from the ink.
    #[gpui_kit::test]
    fn softer_shades_dull_the_ink_and_keep_the_found_part(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::{Theme, ThemeMode};

        fn luminance(c: Hsla) -> f32 {
            let c = c.to_rgb();
            let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        }
        let contrast = |a: Hsla, b: Hsla| (luminance(a).max(luminance(b)) + 0.05) / (luminance(a).min(luminance(b)) + 0.05);
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
        });
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                let rail = cx.theme().sidebar;
                let shades = [MarkShade::Full, MarkShade::Soft, MarkShade::Softer].map(|shade| {
                    let (ink, lit) = shade.colours(cx);
                    let (ink_rail, lit_rail, apart) = (contrast(ink, rail), contrast(lit, rail), contrast(lit, ink));
                    eprintln!("{mode:?} {shade:?}: ink {} lit {}; ink:rail {ink_rail:.2} lit:rail {lit_rail:.2} lit:ink {apart:.2}", ink.to_hex(), lit.to_hex());
                    let seen = if mode == ThemeMode::Dark { 2.8 } else { 1.9 };
                    assert!(lit_rail >= seen && ink_rail >= 4.5, "{mode:?} {shade:?}: {lit_rail} {ink_rail}");
                    (ink_rail, apart)
                });
                assert!(shades[0].0 > shades[1].0 && shades[1].0 > shades[2].0, "{mode:?}: each duller");
                assert!(shades[1].1 >= 2.6, "{mode:?}: soft keeps them apart: {shades:?}");
            });
        }
    }

    /// At rest it is two layers over one cube-shaped box, and between them
    /// they hold exactly the brand file's paths.
    #[gpui_kit::test]
    fn at_rest_it_is_the_brand_file_in_two_layers(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AssetSource as _;
        use gpui_kit::test::TestWindowExt as _;
        let window = crate::system::harness::mount(cx, |_, _| {
            div().child(BrandMark::new("mark", px(32.))).child(BrandMark::new("turning", px(32.)).loading()).into_any_element()
        });
        crate::system::harness::look(cx, window, |window, _| {
            let mark = window.find("mark").bounds();
            assert_eq!(mark.size.height, px(32.));
            assert!(mark.size.width < mark.size.height, "a cube seen from a corner is taller than wide");
            assert_eq!(window.find("mark-ink").bounds(), mark);
            assert_eq!(window.find("mark-lit").bounds(), mark);
            assert_eq!(window.find("turning").bounds().size, mark.size, "the animation takes the same box");
        });
        let paths = |svg: &str| svg.split(" d=\"").skip(1).map(|p| p.split('"').next().unwrap_or_default().to_string()).collect::<Vec<_>>();
        let asset = |path: &str| {
            let bytes = crate::JnanaAssets.load(path).expect("the asset loads").expect("the asset is there");
            paths(&String::from_utf8(bytes.into_owned()).expect("text"))
        };
        let brand = paths(include_str!("../../../brand/logo/jnana-mark.svg"));
        let mut layers = asset("brand/mark-ink.svg");
        let lit = asset("brand/mark-lit.svg");
        assert_eq!(lit.len(), 2, "the selected column and the right face");
        layers.extend(lit);
        layers.sort();
        let mut brand_sorted = brand.clone();
        brand_sorted.sort();
        assert_eq!(layers, brand_sorted);

        // And GPUI's rasterizer draws them, partly covering pixels on the edges.
        for path in [MarkLines::Brand, MarkLines::Wide, MarkLines::Even].into_iter().flat_map(|l| <[_; 2]>::from(l.assets())) {
            let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
            let drawn = cx.update(|cx| cx.svg_renderer().render_single_frame(&bytes, 0.25)).expect("the asset rasterizes");
            let alpha: Vec<u8> = drawn.as_bytes(0).expect("a frame").iter().skip(3).step_by(4).copied().collect();
            assert!(alpha.contains(&255) && alpha.iter().any(|a| (1..255).contains(a)), "{path}: solid inside, soft at the edges");
        }
    }
}
