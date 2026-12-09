//! What's under a point on the canvas: the topmost object there, by its
//! fill, its line, or (a satin drawn as two rails) the column between.

use crate::geom::{FillRule, P, point_inside};
use crate::svg::{Geometry, Shape};

/// Topmost shape under design point `p`. `tol` is the pick tolerance in units.
pub fn hit_test(shapes: &[Shape], p: P, tol: f64) -> Option<usize> {
    hit_test_where(shapes, p, tol, |_| true)
}

/// The topmost object under `p` among those `keep` allows.
pub fn hit_test_where(
    shapes: &[Shape],
    p: P,
    tol: f64,
    keep: impl Fn(usize) -> bool,
) -> Option<usize> {
    // A shape whose box `p` isn't within `tol` of can't be hit: one cheap
    // pass over its points saves the inside and distance tests (most of a
    // traced design's hundreds of objects, every frame the pointer moves).
    let near_box = |pts: &mut dyn Iterator<Item = &P>, tol: f64| {
        let mut b = crate::geom::Bounds::empty();
        pts.for_each(|&q| b.add(q));
        !b.is_empty()
            && p.x >= b.min.x - tol
            && p.x <= b.max.x + tol
            && p.y >= b.min.y - tol
            && p.y <= b.max.y + tol
    };
    shapes
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, _)| keep(*i))
        .find_map(|(i, s)| {
            // (A stroke's box is all its lines': a satin drawn as rails and
            // rungs is hit between them, where no one line's box is.)
            let stroke_tol = match &s.geometry {
                Geometry::Stroke { .. } => crate::design::line_reach(s).max(tol),
                Geometry::Fill { .. } => tol,
            };
            let near = match &s.geometry {
                Geometry::Fill { rings, .. } => rings.iter().any(|r| near_box(&mut r.iter(), tol)),
                Geometry::Stroke { lines, .. } => near_box(
                    &mut lines.iter().flat_map(|(l, _)| l),
                    stroke_tol,
                ),
            };
            if !near {
                return None;
            }
            let hit = match &s.geometry {
                Geometry::Fill { rings, rule } => {
                    point_inside(rings, *rule, p)
                        || rings.iter().any(|r| dist_to_polyline(r, true, p) <= tol)
                }
                Geometry::Stroke { lines, .. } => {
                    lines.iter().any(|(l, closed)| {
                        dist_to_polyline(l, *closed, p) <= stroke_tol
                    }) || column_of(s).is_some_and(|ring| point_inside(&ring, FillRule::EvenOdd, p))
                }
            };
            hit.then_some(i)
        })
}

/// What a satin drawn as its two rails covers: the column between them
/// (the rings of a closed one), where its stitches are, and so where a
/// click picks it. Its lines alone are a hairline each.
fn column_of(s: &Shape) -> Option<Vec<Vec<P>>> {
    let Geometry::Stroke { lines, .. } = &s.geometry else {
        return None;
    };
    if s.params.kind != Some(crate::params::Kind::Satin)
        || s.outline
        || s.is_single_line()
        || lines.len() < 2
    {
        return None;
    }
    let r = crate::stitch::satin::rails_from_subpaths(lines, s.params.satin_rails())?;
    Some(r.outline())
}

/// The topmost shape whose own line (a fill's edge, a line's middle) is
/// within `tol` of `p`, of those to `keep`.
pub fn outline_hit_where(
    shapes: &[Shape],
    p: P,
    tol: f64,
    keep: impl Fn(usize) -> bool,
) -> Option<usize> {
    // (As above, its box first.)
    let on = |pts: &[P], closed: bool, tol: f64| {
        let mut b = crate::geom::Bounds::empty();
        pts.iter().for_each(|&q| b.add(q));
        !b.is_empty()
            && p.x >= b.min.x - tol
            && p.x <= b.max.x + tol
            && p.y >= b.min.y - tol
            && p.y <= b.max.y + tol
            && dist_to_polyline(pts, closed, p) <= tol
    };
    (0..shapes.len()).rev().filter(|&i| keep(i)).find(|&i| match &shapes[i].geometry {
        Geometry::Fill { rings, .. } => rings.iter().any(|r| on(r, true, tol)),
        Geometry::Stroke { lines, .. } => {
            let reach = crate::design::line_reach(&shapes[i]).max(tol);
            lines.iter().any(|(l, closed)| on(l, *closed, reach))
        }
    })
}

/// Whether `s` is a satin drawn as its two rails (see [`column_of`]).
pub fn is_two_rails(s: &Shape) -> bool {
    column_of(s).is_some()
}

pub fn dist_to_polyline(pts: &[P], closed: bool, p: P) -> f64 {
    let n = pts.len();
    if n == 0 {
        return f64::INFINITY;
    }
    if n == 1 {
        return p.dist(pts[0]);
    }
    let segs = if closed { n } else { n - 1 };
    (0..segs)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let ab = b - a;
            let t = if ab.dot(ab) > 1e-12 {
                ((p - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.dist(a + ab * t)
        })
        .fold(f64::INFINITY, f64::min)
}
