//! The faces of the mark's wide-lined drawings as polygons, with the lit part
//! anywhere on its way round the cube: what `BrandMark` paints while it
//! animates, matching the drawing's SVG at rest.
//!
//! Not here: the resting SVG layers, painting or timing (`brand.rs`), or the
//! brand drawing's own animation (also `brand.rs`).

use crate::MarkLines;

/// A point in the drawing's own units (the assets' `viewBox` is
/// `37.933 24 180.133 208`).
pub type MarkPoint = (f32, f32);

const TAN30: f32 = 0.577_35;
/// Half the hexagon's width: one face of the middle row's band.
const HALF: f32 = 90.067;
/// Half a line's width.
const HALF_LINE: f32 = 5.25;
/// The visible ink of the left side; the right side mirrors it.
const LEFT: (f32, f32) = (40.93, 122.75);
/// Length of the lit part and its tail at rest, in faces of the band (four
/// faces go round; the first two are seen).
const LIT: f32 = 1.5;
const REST: f32 = 0.5;

/// Where each row starts and ends at the left outline, top to bottom.
pub(crate) fn row_edges(lines: MarkLines) -> [f32; 6] {
    match lines {
        MarkLines::Brand | MarkLines::Wide => [81.20, 105.47, 117.60, 141.87, 154.00, 178.27],
        MarkLines::Even => [83.79, 107.20, 119.32, 142.73, 154.85, 178.27],
    }
}

fn top_face(lines: MarkLines) -> [MarkPoint; 4] {
    match lines {
        MarkLines::Brand | MarkLines::Wide => [(128., 27.46), (207.56, 73.40), (128., 119.34), (48.44, 73.40)],
        MarkLines::Even => [(128., 27.46), (209.82, 74.70), (128., 121.94), (46.18, 74.70)],
    }
}

/// A row's slice from `x0` to `x1` on the left side (`mirrored`: the same on
/// the right), its top and bottom given at the outline.
fn slice(x0: f32, x1: f32, top: f32, bottom: f32, mirrored: bool) -> Vec<MarkPoint> {
    let slope = |x: f32| (x - LEFT.0) * TAN30;
    let corners = [(x0, bottom + slope(x0)), (x1, bottom + slope(x1)), (x1, top + slope(x1)), (x0, top + slope(x0))];
    corners.into_iter().map(|(x, y)| (if mirrored { 256. - x } else { x }, y)).collect()
}

/// Every face of a wide-lined drawing (`Wide` or `Even`), each with whether
/// it is lit, `turn` of the way round from rest (0 to 1).
pub fn mark_faces(lines: MarkLines, turn: f32) -> Vec<(Vec<MarkPoint>, bool)> {
    let edges = row_edges(lines);
    let mut faces = vec![(top_face(lines).to_vec(), false)];
    for row in [0, 4] {
        for mirrored in [false, true] {
            faces.push((slice(LEFT.0, LEFT.1, edges[row], edges[row + 1], mirrored), false));
        }
    }
    let tail = (REST + 4. * turn).rem_euclid(4.);
    let lit: Vec<(f32, f32)> = [-4., 0., 4.].iter().map(|shift| (tail + shift, tail + shift + LIT)).filter(|(lo, hi)| *hi > 0. && *lo < 2.).collect();
    // The middle row: along the band, 0..1 is the left face and 1..2 the
    // right one, both read left to right.
    for (face, mirrored) in [(0., false), (1., true)] {
        let mut cuts = vec![face, face + 1.];
        for &(lo, hi) in &lit {
            cuts.extend([lo, hi].into_iter().filter(|s| *s > face && *s < face + 1.));
        }
        cuts.sort_by(f32::total_cmp);
        for pair in cuts.windows(2) {
            let (s0, s1) = (pair[0], pair[1]);
            // Across this face in screen units, a line left at each cut.
            let across = |s: f32| if mirrored { 128. + (s - 1.) * HALF } else { 128. - HALF + s * HALF };
            let (near, far) = if mirrored { (256. - LEFT.1, 256. - LEFT.0) } else { LEFT };
            let x0 = if s0 > face { (across(s0) + HALF_LINE).max(near) } else { near };
            let x1 = if s1 < face + 1. { (across(s1) - HALF_LINE).min(far) } else { far };
            // A piece narrower than a line would be a sliver.
            if x1 - x0 < 2. * HALF_LINE {
                continue;
            }
            let middle = (s0 + s1) / 2.;
            let is_lit = lit.iter().any(|&(lo, hi)| lo <= middle && middle <= hi);
            let (a, b) = if mirrored { (256. - x1, 256. - x0) } else { (x0, x1) };
            faces.push((slice(a, b, edges[2], edges[3], mirrored), is_lit));
        }
    }
    faces
}
