//! The faces of the mark's wide-lined drawing as polygons, with the lit part
//! anywhere on its way round the cube: what `BrandMark` paints while it
//! animates, matching the drawing's SVG at rest.
//!
//! Not here: the resting SVG layers, painting or timing (`brand.rs`), or the
//! brand drawing's own animation (also `brand.rs`).

use crate::MarkLines;

/// A point in the drawing's own units (the assets' `viewBox` is
/// `37.933 24 180.133 208`: a 208 cube centred on (128, 128)).
pub type MarkPoint = (f32, f32);

const COS30: f32 = 0.866_025_4;
/// Half the cube's height in the drawing's units.
const HALF_HEIGHT: f32 = 104.;
/// Half a line's width: every line is 10.5 wide.
const HALF_LINE: f32 = 5.25;
/// Length of the lit part and its tail at rest, in faces of the band (four
/// faces go round; the first two are seen). At rest the tail makes the
/// split between the left face's two columns.
const LIT: f32 = 1.5;
const REST: f32 = 0.5;

/// Isometric projection into the drawing's units.
fn project(x: f32, y: f32, z: f32) -> MarkPoint {
    (128. + (x - y) * COS30 * HALF_HEIGHT, 128. + ((x + y) * 0.5 - z) * HALF_HEIGHT)
}

/// The sides' band: 0..1 on the left face, 1..2 on the right one.
fn band(s: f32, z: f32) -> MarkPoint {
    if s <= 1. { project(s, 1., z) } else { project(1., 2. - s, z) }
}

/// Every face of the wide-lined drawing (`Wide` and `Even` are one drawing),
/// each with whether it is lit, `turn` of the way round from rest (0 to 1).
pub fn mark_faces(_lines: MarkLines, turn: f32) -> Vec<(Vec<MarkPoint>, bool)> {
    let top = [project(0., 0., 1.), project(1., 0., 1.), project(1., 1., 1.), project(0., 1., 1.)];
    let mut faces = vec![(crate::brand::inset(&top, HALF_LINE), false)];
    let tail = (REST + 4. * turn).rem_euclid(4.);
    let lit: Vec<(f32, f32)> = [-4., 0., 4.].iter().map(|shift| (tail + shift, tail + shift + LIT)).filter(|(lo, hi)| *hi > 0. && *lo < 2.).collect();
    for face in [0., 1.] {
        let mut cuts = vec![face, face + 1.];
        for &(lo, hi) in &lit {
            cuts.extend([lo, hi].into_iter().filter(|s| *s > face && *s < face + 1.));
        }
        cuts.sort_by(f32::total_cmp);
        for pair in cuts.windows(2) {
            let (s0, s1) = (pair[0], pair[1]);
            // A piece narrower than a line would be a sliver.
            if (s1 - s0) * COS30 * 2. * HALF_HEIGHT < 2. * HALF_LINE * 1.2 {
                continue;
            }
            let middle = (s0 + s1) / 2.;
            let is_lit = lit.iter().any(|&(lo, hi)| lo <= middle && middle <= hi);
            let piece = [band(s0, 0.), band(s1, 0.), band(s1, 1.), band(s0, 1.)];
            faces.push((crate::brand::inset(&piece, HALF_LINE), is_lit));
        }
    }
    faces
}
