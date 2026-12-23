//! The Jnana mark: three table rows stacked into an isometric cube, the middle
//! row stopping at half its length with the part the query found lit. The
//! geometry is the approved one (see `brand/source/build.py` and
//! `docs/DESIGN.md`, "Brand mark and loading animation"); it is never redrawn
//! or re-proportioned for small sizes.
//!
//! At rest it is two SVG layers, the ink rows and the lit part (the paths of
//! `brand/logo/jnana-mark.svg`, `assets/brand/`), each rasterized by GPUI at
//! twice the size and tinted. `BrandMark::loading` draws it as vector paths
//! instead, so the lit part can travel around the cube along the middle row,
//! one turn per two seconds. Repeating animations render their start state when
//! the platform asks for reduced motion, and the start state is the mark at
//! rest.
//!
//! Not here: the splash or About screens that place it (the app), or the app
//! icon files (`brand/`).

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Animation, AnimationExt as _, App, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, canvas, div, point, px, svg,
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
    let mut out = vec![(vec![project(0., 0., 1.), project(1., 0., 1.), project(1., 1., 1.), project(0., 1., 1.)], Part::Ink)];
    for k in [0usize, 2] {
        let z0 = k as f32 * (ROW + GAP);
        let z1 = z0 + ROW;
        out.push((vec![project(0., 1., z0), project(1., 1., z0), project(1., 1., z1), project(0., 1., z1)], Part::Ink));
        out.push((vec![project(1., 0., z0), project(1., 1., z0), project(1., 1., z1), project(1., 0., z1)], Part::Ink));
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
            let part = if lit.iter().any(|&(lo, hi)| lo <= mid && mid <= hi) { Part::Lit } else { Part::Ink };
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

/// How wide the mark's lines are at rest. The brand's drawing has thinner
/// lines where the faces meet than between the rows; the other makes every
/// line alike, and is a proposal (board "rail-mark").
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MarkLines {
    /// The brand file's drawing.
    #[default]
    Brand,
    /// Every line as wide as the gap between rows; the top face gives up the room.
    Wide,
}

impl MarkLines {
    /// The ink layer and the lit layer.
    fn assets(self) -> (&'static str, &'static str) {
        match self {
            Self::Brand => ("brand/mark-ink.svg", "brand/mark-lit.svg"),
            Self::Wide => ("brand/mark-wide-ink.svg", "brand/mark-wide-lit.svg"),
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
    lines: MarkLines,
}

impl BrandMark {
    pub fn new(id: impl Into<ElementId>, height: Pixels) -> Self {
        Self { id: id.into(), height, loading: false, ink: None, lines: MarkLines::Brand }
    }

    /// The width of its lines at rest (the animation is always the brand's).
    pub fn lines(mut self, lines: MarkLines) -> Self {
        self.lines = lines;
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

    fn canvas(height: Pixels, tail: f32, ink: Hsla, lit: Hsla) -> impl IntoElement {
        let h = f32::from(height);
        canvas(|_, _, _| (), move |bounds, _, window, _| paint_mark(bounds.origin, h, tail, ink, lit, window)).size_full()
    }
}

impl RenderOnce for BrandMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ink, lit) = (self.ink.unwrap_or(cx.theme().foreground), cx.theme().primary);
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
        if self.loading {
            let turning = div().size_full().with_animation(id, Animation::new(LOADING_TURN).repeat(), move |el, t| {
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
        // Static mark: top + two full rows (2 faces each) + middle row as
        // ink half, lit half and lit right face.
        let f = faces(REST);
        assert_eq!(f.len(), 1 + 4 + 3);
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
        use gpui_kit::AssetSource as _;
        let mut faces: Vec<Vec<Pt>> = Vec::new();
        for path in layers {
            let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
            for d in std::str::from_utf8(&bytes).expect("text").split(" d=\"").skip(1) {
                let d = d.split('"').next().expect("closed").trim_end_matches('Z');
                let numbers: Vec<f32> = d.split(['M', 'L', ' ']).filter_map(|n| n.parse().ok()).collect();
                faces.push(numbers.chunks(2).map(|p| (p[0], p[1])).collect());
            }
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

    /// The brand drawing has two line widths; the proposal has one. The
    /// eight lines are twelve straight segments: two under the top face, the
    /// front edge in three, the split, and six of row gap (the split halves
    /// the two on the left).
    #[test]
    fn the_proposal_makes_every_line_alike() {
        let (ink, lit) = MarkLines::Wide.assets();
        let widths = line_widths([ink, lit]);
        eprintln!("Wide: {widths:?}");
        assert_eq!(widths.len(), 12, "{widths:?}");
        assert!(widths.iter().all(|w| (w - 10.5).abs() < 0.02), "{widths:?}");
        let (ink, lit) = MarkLines::Brand.assets();
        let today = line_widths([ink, lit]);
        eprintln!("Brand: {today:?}");
        assert_eq!(today.iter().filter(|w| (**w - 6.).abs() < 0.02).count(), 6, "{today:?}");
        assert_eq!(today.iter().filter(|w| (**w - 10.5).abs() < 0.02).count(), 6, "{today:?}");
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
        assert_eq!(lit.len(), 2, "the found part's two faces");
        layers.extend(lit);
        layers.sort();
        let mut brand_sorted = brand.clone();
        brand_sorted.sort();
        assert_eq!(layers, brand_sorted);

        // And GPUI's rasterizer draws them, partly covering pixels on the edges.
        for path in [MarkLines::Brand, MarkLines::Wide].into_iter().flat_map(|l| <[_; 2]>::from(l.assets())) {
            let bytes = crate::JnanaAssets.load(path).expect("loads").expect("there");
            let drawn = cx.update(|cx| cx.svg_renderer().render_single_frame(&bytes, 0.25)).expect("the asset rasterizes");
            let alpha: Vec<u8> = drawn.as_bytes(0).expect("a frame").iter().skip(3).step_by(4).copied().collect();
            assert!(alpha.contains(&255) && alpha.iter().any(|a| (1..255).contains(a)), "{path}: solid inside, soft at the edges");
        }
    }
}
