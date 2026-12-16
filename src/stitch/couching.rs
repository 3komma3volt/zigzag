//! Couching: yarn laid on the cloth and held down by the needle thread, as
//! Brother's Stellaire and Luminaire sew it with the embroidery couching
//! foot "Y". The yarn comes out of a hole in the foot beside the needle,
//! so it lies wherever the needle has been; the stitch only has to hold it.
//!
//! Brother's couching stitch is a row of small triangles, each pointing
//! the way the line is sewn. The needle goes forward along the line to
//! the triangle's point, back to one corner of its base, across the yarn
//! to the other corner, forward to the point again, and on along the line
//! to the next triangle. Only one stitch of each goes backward: stitches
//! that go back over the yarn catch on the foot.
//!
//! ```text
//!        BL
//!        |\
//!   ---- B--A ---- B--A ---->  the way it's sewn
//!        |/
//!        BR
//! ```

use crate::boolean;
use crate::geom::{FillRule, P, Polyline, segment_inside, stitch_along};
use crate::stitch::stroke::RUN_TOLERANCE;

/// The longest stitch on the line before the first triangle and after
/// the last, units (2.5 mm).
const LEAD_LEN: f64 = 25.0;

/// How long a triangle is along the line, as a share of its width: about
/// as long as it's wide, as Brother's are.
const LENGTH_PER_WIDTH: f64 = 1.0;

/// The longest a triangle may be along the line, as a share of the pitch:
/// there's always a stitch along the line between two of them.
const MOST_OF_PITCH: f64 = 0.7;

/// A line of points and how far along it each one is.
struct Measured {
    pts: Polyline,
    at: Vec<f64>,
}

impl Measured {
    fn new(line: &[P], closed: bool) -> Measured {
        let mut pts: Polyline = Vec::with_capacity(line.len() + 1);
        for &q in line {
            if pts.last().is_none_or(|l: &P| l.dist(q) > 1e-6) {
                pts.push(q);
            }
        }
        if closed && pts.len() > 2 && pts[0].dist(pts[pts.len() - 1]) > 1e-6 {
            pts.push(pts[0]);
        }
        let mut at = Vec::with_capacity(pts.len());
        let mut s = 0.0;
        for (i, q) in pts.iter().enumerate() {
            if i > 0 {
                s += pts[i - 1].dist(*q);
            }
            at.push(s);
        }
        Measured { pts, at }
    }

    fn total(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// The segment `s` is on: the index of its first point.
    fn segment(&self, s: f64) -> usize {
        let k = self.at.partition_point(|&a| a <= s);
        k.saturating_sub(1).min(self.pts.len().saturating_sub(2))
    }

    /// The point `s` along the line.
    fn point(&self, s: f64) -> P {
        let k = self.segment(s);
        let len = self.at[k + 1] - self.at[k];
        let t = if len > 1e-12 {
            ((s - self.at[k]) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.pts[k].lerp(self.pts[k + 1], t)
    }

    /// The line from `a` to `b` along it (`a` < `b`), its corners included.
    fn between(&self, a: f64, b: f64) -> Polyline {
        let mut out = vec![self.point(a)];
        // Only the corners in this gap. A fill may be one long spiral
        // with thousands of gaps along the same measured line.
        let lo = self.at.partition_point(|&s| s <= a + 1e-9);
        let hi = self.at.partition_point(|&s| s < b - 1e-9);
        if lo < hi {
            out.extend_from_slice(&self.pts[lo..hi]);
        }
        out.push(self.point(b));
        out
    }
}

/// Running stitches along `m` from `a` to `b`, the first point left out
/// (the needle is there already).
fn run(out: &mut Polyline, m: &Measured, a: f64, b: f64) {
    if b - a < 1e-6 {
        return;
    }
    let way = stitch_along(&m.between(a, b), LEAD_LEN, RUN_TOLERANCE);
    out.extend(way.into_iter().skip(1));
}

/// How long the triangles of a couching stitch `width` wide are along the
/// line, `pitch` apart.
pub fn triangle_length(pitch: f64, width: f64) -> f64 {
    (width * LENGTH_PER_WIDTH).min(pitch * MOST_OF_PITCH)
}

/// Couching along `line`: a triangle `width` across every `pitch` (both
/// units), each pointing the way the line goes, with running stitch to
/// the first one and on from the last. The triangles are spread so the
/// line's two ends are left the same. A line too short for one triangle
/// is sewn as running stitch.
pub fn couching(line: &[P], closed: bool, pitch: f64, width: f64) -> Polyline {
    let m = Measured::new(line, closed);
    if m.pts.len() < 2 {
        return m.pts;
    }
    let total = m.total();
    let pitch = pitch.max(1.0);
    let len = triangle_length(pitch, width);
    let half = width / 2.0;
    let mut out = vec![m.pts[0]];
    if total < len + 1e-6 || width <= 0.0 {
        run(&mut out, &m, 0.0, total);
        return out;
    }
    let n = ((total - len) / pitch).floor() as usize + 1;
    let lead = (total - ((n - 1) as f64 * pitch + len)) / 2.0;
    let mut here = 0.0;
    for k in 0..n {
        let s = lead + k as f64 * pitch;
        run(&mut out, &m, here, s);
        let (b, a) = (m.point(s), m.point(s + len));
        let side = (a - b).norm().perp() * half;
        out.extend([a, b + side, b - side, a]);
        here = s + len;
    }
    run(&mut out, &m, here, total);
    out
}

/// The point of the closed ring `r` nearest `q`: the index of the segment
/// it's on and the point.
fn nearest_on_ring(r: &[P], q: P) -> (usize, P) {
    let n = r.len();
    let mut best = (0, r[0], f64::INFINITY);
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        let ab = b - a;
        let l2 = ab.dot(ab);
        let t = if l2 > 1e-12 {
            ((q - a).dot(ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p = a.lerp(b, t);
        let d = p.dist(q);
        if d < best.2 {
            best = (i, p, d);
        }
    }
    (best.0, best.1)
}

/// Once round the closed ring `r` from `p` on its segment `i`, back to `p`.
fn round_from(r: &[P], i: usize, p: P) -> Polyline {
    let n = r.len();
    let mut out = vec![p];
    for k in 1..=n {
        let q = r[(i + k) % n];
        if out.last().is_none_or(|l: &P| l.dist(q) > 1e-6) {
            out.push(q);
        }
    }
    if out.last().is_none_or(|l: &P| l.dist(p) > 1e-6) {
        out.push(p);
    }
    out
}

/// Lines of yarn that fill a shape: rings following its outline `gap`
/// apart, the first half a gap inside the edge, each led on to the next
/// one in with a short step across, so the yarn goes round and round
/// inward in as few lines as it can (each line is a machine stop). Where
/// the shape parts as it narrows, or a ring can't be reached from the one
/// outside it without leaving the shape, a new line starts.
///
/// With them, the parts too narrow to have a row (a bar, a thin arm), each
/// as rings, and whether it's a whole part of the shape.
pub fn fill_lines(rings: &[Polyline], rule: FillRule, gap: f64) -> (Vec<Polyline>, Vec<(Vec<Polyline>, bool)>) {
    let gap = gap.max(1.0);
    // The rings, level by level from the edge in.
    let mut levels: Vec<Vec<Polyline>> = Vec::new();
    let mut d = gap * 0.5;
    for _ in 0..2000 {
        let level: Vec<Polyline> = boolean::offset(rings, rule, -d)
            .into_iter()
            .map(|r| {
                let mut r = r;
                if r.len() > 1 && r[0].dist(r[r.len() - 1]) < 1e-6 {
                    r.pop();
                }
                r
            })
            .filter(|r| r.len() >= 3 && boolean::ring_area(r).abs() > gap * gap)
            .collect();
        if level.is_empty() {
            break;
        }
        levels.push(level);
        d += gap;
    }
    let mut used: Vec<Vec<bool>> = levels.iter().map(|l| vec![false; l.len()]).collect();
    let mut lines = Vec::new();
    loop {
        // Start on the outermost ring not sewn yet, the biggest of its level.
        let Some((lv, k)) = levels.iter().enumerate().find_map(|(lv, l)| {
            (0..l.len())
                .filter(|&k| !used[lv][k])
                .max_by(|&a, &b| {
                    boolean::ring_area(&l[a])
                        .abs()
                        .total_cmp(&boolean::ring_area(&l[b]).abs())
                })
                .map(|k| (lv, k))
        }) else {
            break;
        };
        let (mut lv, mut k) = (lv, k);
        used[lv][k] = true;
        let mut line = round_from(&levels[lv][k], 0, levels[lv][k][0]);
        loop {
            let here = *line.last().unwrap();
            let next = levels.get(lv + 1).and_then(|l| {
                (0..l.len())
                    .filter(|&j| !used[lv + 1][j])
                    .map(|j| (j, nearest_on_ring(&l[j], here)))
                    .filter(|(_, (_, p))| {
                        p.dist(here) <= gap * 2.0
                            && segment_inside(rings, rule, here, *p, gap * 0.25)
                    })
                    .min_by(|a, b| a.1.1.dist(here).total_cmp(&b.1.1.dist(here)))
            });
            let Some((j, (i, p))) = next else {
                break;
            };
            lv += 1;
            k = j;
            used[lv][k] = true;
            line.extend(round_from(&levels[lv][k], i, p));
        }
        if line.len() >= 2 {
            lines.push(line);
        }
    }
    // What the outermost rows, as wide as they are, don't come to.
    let rowed = levels.first().map(|l| boolean::offset(l, FillRule::EvenOdd, gap * 0.5 + 1.0));
    let narrow = boolean::parts(rings, rule)
        .into_iter()
        .flat_map(|part| {
            let inside = |p: &P| crate::geom::point_inside(&part, FillRule::EvenOdd, *p);
            if !levels.first().is_some_and(|l| l.iter().flatten().any(inside)) {
                return vec![(part, true)];
            }
            let bare = boolean::difference(&part, FillRule::EvenOdd, rowed.as_deref().unwrap_or_default());
            boolean::parts(&bare, FillRule::EvenOdd).into_iter().map(|p| (p, false)).collect()
        })
        .collect();
    (lines, narrow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_gaps_keep_only_interior_corners() {
        let line = [P::new(0., 0.), P::new(10., 0.), P::new(10., 10.)];
        let m = Measured::new(&line, true);
        for (a, b) in [
            (0., 10.),
            (5., 20.),
            (10., m.total()),
            (10. - 1e-10, 20. + 1e-10),
        ] {
            let mut expected = vec![m.point(a)];
            for (&p, &s) in m.pts.iter().zip(&m.at) {
                if s > a + 1e-9 && s < b - 1e-9 {
                    expected.push(p);
                }
            }
            expected.push(m.point(b));
            assert_eq!(m.between(a, b), expected);
        }
    }

    fn straight(len: f64) -> Polyline {
        vec![P::new(0.0, 0.0), P::new(len, 0.0)]
    }

    /// The stitches that go back against the way the line is sewn.
    fn backward(pts: &[P], dir: P) -> usize {
        pts.windows(2)
            .filter(|w| (w[1] - w[0]).dot(dir) < -1e-6)
            .count()
    }

    #[test]
    fn a_triangle_every_pitch_pointing_ahead() {
        // 30 mm, a triangle every 3 mm, 1.8 mm wide.
        let pts = couching(&straight(300.0), false, 30.0, 18.0);
        assert_eq!(pts.first(), Some(&P::new(0.0, 0.0)));
        assert_eq!(pts.last(), Some(&P::new(300.0, 0.0)));
        // Each triangle's base: the two points off the line.
        let bases: Vec<&[P]> = pts
            .windows(2)
            .filter(|w| w[0].y.abs() > 1.0 && w[1].y.abs() > 1.0)
            .collect();
        assert_eq!(bases.len(), 10);
        for w in bases.windows(2) {
            assert!((w[1][0].x - w[0][0].x - 30.0).abs() < 1e-6, "a pitch apart");
        }
        for b in &bases {
            assert!(
                ((b[0].y - b[1].y).abs() - 18.0).abs() < 1e-6,
                "as wide as asked"
            );
            assert!((b[0].x - b[1].x).abs() < 1e-6, "square across the line");
        }
        // One stitch back in each triangle, no more.
        assert_eq!(backward(&pts, P::new(1.0, 0.0)), 10);
        // Nothing further from the line than half the width.
        assert!(pts.iter().all(|p| p.y.abs() <= 9.0 + 1e-6));
    }

    #[test]
    fn the_ends_are_left_alike() {
        let pts = couching(&straight(317.0), false, 30.0, 18.0);
        let first = pts.iter().find(|p| p.y.abs() > 1.0).unwrap().x;
        let last_point = pts
            .iter()
            .rev()
            .find(|p| p.y.abs() < 1e-6 && p.x < 316.0)
            .unwrap()
            .x;
        // The first base is as far from the start as the last point is
        // from the end.
        assert!(
            (first - (317.0 - last_point)).abs() < 1e-6,
            "{first} {last_point}"
        );
    }

    #[test]
    fn a_short_line_is_a_run() {
        let pts = couching(&straight(10.0), false, 30.0, 18.0);
        assert_eq!(pts, straight(10.0));
    }

    #[test]
    fn it_follows_a_curve_and_closes() {
        let ring: Polyline = (0..64)
            .map(|i| {
                let t = i as f64 / 64.0 * std::f64::consts::TAU;
                P::new(200.0 * t.cos(), 200.0 * t.sin())
            })
            .collect();
        let pts = couching(&ring, true, 30.0, 18.0);
        assert!(
            pts[0].dist(*pts.last().unwrap()) < 1e-6,
            "back at the start"
        );
        for p in &pts {
            let r = p.len();
            assert!(
                (r - 200.0).abs() <= 9.5,
                "within half the width of the ring: {r}"
            );
        }
        // About one triangle per 3 mm of its 125.7 mm.
        // (A base: both its ends off the ring.)
        let off = |p: &P| (p.len() - 200.0).abs() > 8.0;
        let bases = pts.windows(2).filter(|w| off(&w[0]) && off(&w[1])).count();
        assert!((40..=42).contains(&bases), "{bases}");
    }

    #[test]
    fn no_stitch_is_longer_than_a_lead() {
        let pts = couching(&straight(1000.0), false, 60.0, 18.0);
        assert!(pts.windows(2).all(|w| w[0].dist(w[1]) <= LEAD_LEN + 1e-6));
    }

    #[test]
    fn a_filled_square_is_one_line_going_round_inward() {
        // 20 mm square, rows 1.8 mm apart.
        let sq = vec![
            P::new(0.0, 0.0),
            P::new(200.0, 0.0),
            P::new(200.0, 200.0),
            P::new(0.0, 200.0),
        ];
        let (lines, _) = fill_lines(&[sq.clone()], FillRule::NonZero, 18.0);
        assert_eq!(lines.len(), 1, "one line, one stop");
        let l = &lines[0];
        // Inside the square, the outer row half a gap in.
        assert!(l.iter().all(|p| p.x >= 8.9 && p.x <= 191.1 && p.y >= 8.9 && p.y <= 191.1));
        // About 5 rings (100 mm in / 18 per row, the last ones small):
        // the yarn's long, and it ends near the middle.
        let len: f64 = l.windows(2).map(|w| w[0].dist(w[1])).sum();
        assert!(len > 2000.0, "{len}");
        assert!(l.last().unwrap().dist(P::new(100.0, 100.0)) < 40.0);
        // No step between rings longer than two rows.
        assert!(l.windows(2).all(|w| w[0].dist(w[1]) < 200.0));
    }

    #[test]
    fn a_ring_with_a_hole_is_filled_around_it() {
        let ring = |r: f64, n: usize, ccw: bool| -> Polyline {
            (0..n)
                .map(|i| {
                    let t = i as f64 / n as f64 * std::f64::consts::TAU * if ccw { 1.0 } else { -1.0 };
                    P::new(r * t.cos(), r * t.sin())
                })
                .collect()
        };
        let (lines, _) = fill_lines(&[ring(200.0, 96, true), ring(80.0, 64, false)], FillRule::EvenOdd, 18.0);
        assert!(!lines.is_empty());
        for p in lines.iter().flatten() {
            let r = p.len();
            assert!((80.0..=200.0).contains(&r), "stays between the hole and the edge: {r}");
        }
    }
}
