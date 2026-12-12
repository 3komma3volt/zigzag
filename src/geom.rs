//! Small 2D geometry toolkit. All coordinates are in embroidery units (0.1 mm),
//! with +y pointing down (the same convention as SVG and PES).

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f64,
    pub y: f64,
}

impl P {
    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    #[inline]
    pub fn dot(self, o: P) -> f64 {
        self.x * o.x + self.y * o.y
    }
    #[inline]
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    #[inline]
    pub fn dist(self, o: P) -> f64 {
        (self - o).len()
    }
    /// Compare with a stitch-length threshold. Most steps clear it on
    /// one axis alone. Use hypot for diagonals and non-finite inputs so
    /// decisions at the rounding boundary stay identical.
    #[inline]
    pub(crate) fn at_least(self, other: P, min: f64) -> bool {
        let d = self - other;
        (d.x.is_finite() && d.y.is_finite() && (d.x.abs() >= min || d.y.abs() >= min))
            || d.len() >= min
    }
    #[inline]
    pub fn norm(self) -> P {
        let l = self.len();
        if l > 1e-12 {
            self * (1.0 / l)
        } else {
            P::new(0.0, 0.0)
        }
    }
    /// Perpendicular (rotated 90° clockwise / right of travel in y-down space).
    #[inline]
    pub fn perp(self) -> P {
        P::new(-self.y, self.x)
    }
    #[inline]
    pub fn rotate(self, cos: f64, sin: f64) -> P {
        P::new(self.x * cos - self.y * sin, self.x * sin + self.y * cos)
    }
    #[inline]
    pub fn lerp(self, o: P, t: f64) -> P {
        self + (o - self) * t
    }
}

impl Add for P {
    type Output = P;
    #[inline]
    fn add(self, o: P) -> P {
        P::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for P {
    type Output = P;
    #[inline]
    fn sub(self, o: P) -> P {
        P::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for P {
    type Output = P;
    #[inline]
    fn mul(self, s: f64) -> P {
        P::new(self.x * s, self.y * s)
    }
}
impl Neg for P {
    type Output = P;
    #[inline]
    fn neg(self) -> P {
        P::new(-self.x, -self.y)
    }
}

pub type Polyline = Vec<P>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

impl FillRule {
    #[inline]
    pub fn inside(self, winding: i32) -> bool {
        match self {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding & 1 == 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: P,
    pub max: P,
}

impl Bounds {
    pub fn empty() -> Self {
        Bounds {
            min: P::new(f64::INFINITY, f64::INFINITY),
            max: P::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
    #[inline]
    pub fn add(&mut self, p: P) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
    pub fn width(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            self.max.x - self.min.x
        }
    }
    pub fn height(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            self.max.y - self.min.y
        }
    }
    pub fn center(&self) -> P {
        if self.is_empty() {
            P::default()
        } else {
            self.min.lerp(self.max, 0.5)
        }
    }
}

/// Winding number of `p` with respect to closed `rings`.
pub fn winding(rings: &[Polyline], p: P) -> i32 {
    let mut w = 0;
    for ring in rings {
        let n = ring.len();
        if n < 3 {
            continue;
        }
        let mut a = ring[n - 1];
        for &b in ring {
            if a.y <= p.y {
                if b.y > p.y && cross(b - a, p - a) > 0.0 {
                    w += 1;
                }
            } else if b.y <= p.y && cross(b - a, p - a) < 0.0 {
                w -= 1;
            }
            a = b;
        }
    }
    w
}

#[inline]
pub fn cross(a: P, b: P) -> f64 {
    a.x * b.y - a.y * b.x
}

pub fn point_inside(rings: &[Polyline], rule: FillRule, p: P) -> bool {
    rule.inside(winding(rings, p))
}

/// Closed rings with their edges sorted into bands by height, for asking
/// of many points whether each is inside (the bins method): the answer
/// [`point_inside`] gives, worked out the same way, from only the edges
/// that pass the point's height instead of every edge there is.
#[derive(Clone, Debug)]
pub struct Banded {
    /// Of every point of the rings.
    pub bounds: Bounds,
    rule: FillRule,
    /// Bands to a unit of height, counted from the top of `bounds`.
    per: f64,
    /// Where each band's edges begin in `edges`, and after the last, where
    /// they end.
    starts: Vec<u32>,
    edges: Vec<(P, P)>,
}

impl Banded {
    pub fn new(rings: &[Polyline], rule: FillRule) -> Banded {
        let mut bounds = Bounds::empty();
        rings.iter().flatten().for_each(|&p| bounds.add(p));
        // The edges a point's winding can count: not a level one, which
        // no height is strictly between the ends of.
        let mut all: Vec<(P, P)> = Vec::new();
        for ring in rings {
            let n = ring.len();
            if n < 3 {
                continue;
            }
            let mut a = ring[n - 1];
            for &b in ring {
                if a.y != b.y && !a.y.is_nan() && !b.y.is_nan() {
                    all.push((a, b));
                }
                a = b;
            }
        }
        let height = bounds.max.y - bounds.min.y;
        // About two edges to a band; fewer bands where the edges are tall
        // (each is in every band it passes), so the index stays within a
        // few times the size of the rings.
        let mut n = if height.is_finite() && height > 0.0 { (all.len() / 2).clamp(1, 4096) } else { 1 };
        loop {
            let per = if n > 1 { n as f64 / height } else { 0.0 };
            let band = |y: f64| (((y - bounds.min.y) * per) as usize).min(n - 1);
            let span = |&(a, b): &(P, P)| (band(a.y.min(b.y)), band(a.y.max(b.y)));
            // (How many it would hold, before any of it is made: with
            // too many bands for tall edges it's tried again with fewer.)
            let total: usize = all.iter().map(|e| span(e)).map(|(lo, hi)| hi - lo + 1).sum();
            if n > 1 && total > all.len() * 8 {
                n /= 2;
                continue;
            }
            let mut starts = vec![0u32; n + 1];
            for e in &all {
                let (lo, hi) = span(e);
                for s in &mut starts[lo + 1..=hi + 1] {
                    *s += 1;
                }
            }
            for k in 1..=n {
                starts[k] += starts[k - 1];
            }
            let mut edges = vec![(P::default(), P::default()); total];
            let mut next: Vec<u32> = starts[..n].to_vec();
            for e in &all {
                let (lo, hi) = span(e);
                for k in lo..=hi {
                    edges[next[k] as usize] = *e;
                    next[k] += 1;
                }
            }
            return Banded { bounds, rule, per, starts, edges };
        }
    }

    /// Whether `p` is inside the rings.
    pub fn inside(&self, p: P) -> bool {
        let b = &self.bounds;
        if !(p.x >= b.min.x && p.x <= b.max.x && p.y >= b.min.y && p.y <= b.max.y) {
            return false;
        }
        let k = (((p.y - b.min.y) * self.per) as usize).min(self.starts.len() - 2);
        let mut w = 0;
        for &(a, b) in &self.edges[self.starts[k] as usize..self.starts[k + 1] as usize] {
            if a.y <= p.y {
                if b.y > p.y && cross(b - a, p - a) > 0.0 {
                    w += 1;
                }
            } else if b.y <= p.y && cross(b - a, p - a) < 0.0 {
                w -= 1;
            }
        }
        self.rule.inside(w)
    }

    /// [`segment_inside`] of the rings.
    pub fn segment_inside(&self, a: P, b: P, step: f64) -> bool {
        let d = a.dist(b);
        let n = (d / step).ceil().max(1.0) as usize;
        (1..n).all(|i| self.inside(a.lerp(b, i as f64 / n as f64)))
    }
}

/// True if the straight segment a→b stays inside the shape (sampled every `step`).
pub fn segment_inside(rings: &[Polyline], rule: FillRule, a: P, b: P, step: f64) -> bool {
    let d = a.dist(b);
    let n = (d / step).ceil().max(1.0) as usize;
    (1..n).all(|i| point_inside(rings, rule, a.lerp(b, i as f64 / n as f64)))
}

pub fn polyline_length(pts: &[P]) -> f64 {
    pts.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// The convex hull of `pts`, its corners in order round it (Andrew's
/// monotone chain): none in a straight line between two others.
pub fn convex_hull(pts: &[P]) -> Polyline {
    let mut pts: Vec<P> = pts.iter().copied().filter(|q| q.x.is_finite() && q.y.is_finite()).collect();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| a.dist(*b) < 1e-12);
    if pts.len() < 3 {
        return pts;
    }
    let mut hull: Polyline = Vec::with_capacity(pts.len() + 1);
    for half in 0..2 {
        let start = hull.len();
        let walk: Box<dyn Iterator<Item = &P>> =
            if half == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &q in walk {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 1] - hull[hull.len() - 2], q - hull[hull.len() - 1]) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

/// Flatten a quadratic Bézier into `out` (excluding the start point).
pub fn flatten_quad(p0: P, p1: P, p2: P, tol: f64, out: &mut Polyline) {
    // Wang's formula for degree 2.
    let dd = (p0 - p1 * 2.0 + p2).len();
    let n = ((0.25 * dd / tol).sqrt().ceil() as usize).clamp(1, 512);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let mt = 1.0 - t;
        out.push(p0 * (mt * mt) + p1 * (2.0 * mt * t) + p2 * (t * t));
    }
}

/// Flatten a cubic Bézier into `out` (excluding the start point).
pub fn flatten_cubic(p0: P, p1: P, p2: P, p3: P, tol: f64, out: &mut Polyline) {
    // Wang's formula for degree 3.
    let dd = (p0 - p1 * 2.0 + p2).len().max((p1 - p2 * 2.0 + p3).len());
    let n = ((0.75 * dd / tol).sqrt().ceil() as usize).clamp(1, 1024);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let mt = 1.0 - t;
        out.push(
            p0 * (mt * mt * mt)
                + p1 * (3.0 * mt * mt * t)
                + p2 * (3.0 * mt * t * t)
                + p3 * (t * t * t),
        );
    }
}

/// Remove consecutive points closer than `min` (keeps first and last).
pub fn dedupe(pts: &mut Polyline, min: f64) {
    if pts.len() < 3 {
        return;
    }
    let last = *pts.last().unwrap();
    // Compact in place. The write cursor never passes the read cursor.
    let mut kept = 1;
    for i in 1..pts.len() - 1 {
        let p = pts[i];
        if pts[kept - 1].at_least(p, min) {
            pts[kept] = p;
            kept += 1;
        }
    }
    // As many as are too near the last, which stays.
    while kept > 1 && pts[kept - 1].dist(last) < min {
        kept -= 1;
    }
    if pts[kept - 1].dist(last) > 1e-9 {
        pts[kept] = last;
        kept += 1;
    }
    pts.truncate(kept);
}

/// Resample a polyline into stitches no longer than `len`, keeping every vertex
/// (corners stay sharp). Segments are split evenly.
pub fn resample_keep_corners(pts: &[P], len: f64) -> Polyline {
    let mut out = Vec::with_capacity(pts.len() * 2);
    if let Some(&first) = pts.first() {
        out.push(first);
    }
    for w in pts.windows(2) {
        let d = w[0].dist(w[1]);
        if d < 1e-9 {
            continue;
        }
        let n = (d / len).ceil().max(1.0) as usize;
        for i in 1..=n {
            out.push(w[0].lerp(w[1], i as f64 / n as f64));
        }
    }
    out
}

/// Running stitches along a line: each as long as `len` allows, the same
/// length from one corner to the next, and shorter only where the line
/// curves, so that none strays more than `tol` from it. The line's own
/// points are where it was flattened, not where the needle goes: only its
/// ends and its corners (a turn of 45° or more) are sewn exactly.
///
/// This is the running stitch of Ink/Stitch (`even_running_stitch`: split
/// at corners, divide each piece evenly, hold each stitch inside a sleeve
/// `tol` wide, after Zhao and Saalfeld's line simplification) and what
/// Wilcom calls a variable run length with a chord gap. Keeping every
/// point instead ([`resample_keep_corners`]) sews a finely flattened
/// curve, or an outline moved inward, in stitches a tenth of a millimetre
/// long: the thread frays at the needle and breaks.
pub fn stitch_along(pts: &[P], len: f64, tol: f64) -> Polyline {
    let mut line: Polyline = Vec::with_capacity(pts.len());
    for &p in pts {
        if line.last().is_none_or(|q: &P| q.dist(p) > 1e-9) {
            line.push(p);
        }
    }
    if line.len() < 2 || len <= 0.0 {
        return line;
    }
    let mut out = vec![line[0]];
    let mut from = 0;
    let mut piece_len = 0.0;
    for i in 1..line.len() {
        piece_len += line[i - 1].dist(line[i]);
        let corner = i + 1 < line.len() && {
            let (a, b) = ((line[i] - line[i - 1]).norm(), (line[i + 1] - line[i]).norm());
            a.dot(b) <= std::f64::consts::FRAC_1_SQRT_2
        };
        // (A corner right after another is one corner: an outline moved
        // inward turns each of its corners in two steps.)
        if i + 1 == line.len() || (corner && piece_len >= 2.0 * tol) {
            stitch_piece(&line[from..=i], len, tol, &mut out);
            from = i;
            piece_len = 0.0;
        }
    }
    out
}

/// [`stitch_along`] for one piece of a line, between two corners: its
/// stitches after the first point, onto `out`.
fn stitch_piece(q: &[P], len: f64, tol: f64, out: &mut Polyline) {
    // How far along the piece each point is.
    let mut at = Vec::with_capacity(q.len());
    let mut total = 0.0;
    at.push(0.0);
    for w in q.windows(2) {
        total += w[0].dist(w[1]);
        at.push(total);
    }
    let point_at = |s: f64| {
        let k = at.partition_point(|&a| a < s).clamp(1, q.len() - 1);
        let seg = at[k] - at[k - 1];
        let t = if seg > 1e-12 { ((s - at[k - 1]) / seg).clamp(0.0, 1.0) } else { 1.0 };
        q[k - 1].lerp(q[k], t)
    };
    // Each stitch: where it ends, and how far along the piece that is.
    let mut sewn: Vec<(P, f64)> = Vec::new();
    let (mut last, mut last_at, mut next) = (q[0], 0.0, 1);
    while next < q.len() {
        let left = total - last_at;
        if left < 1e-9 {
            break;
        }
        let step = left / (left / len).ceil().max(1.0) + 1e-6;
        let (p, k) = take_stitch(last, q, next, step, tol);
        let p_at = if k >= q.len() { total } else { at[k - 1] + q[k - 1].dist(p) };
        // (Always onward: a stitch that got nowhere goes to the next point.)
        let (p, p_at, k) = if p_at > last_at + 1e-9 {
            (p, p_at, k)
        } else {
            (q[next], at[next], next + 1)
        };
        sewn.push((p, p_at));
        (last, last_at, next) = (p, p_at, k);
    }
    // Round a curve the stitches are as long as the curve lets them be,
    // and what's left over at the end can be next to nothing: that and
    // the stitch before it are sewn as two of the same length instead.
    let n = sewn.len();
    if n >= 2 {
        let a = if n >= 3 { sewn[n - 3].1 } else { 0.0 };
        let (b, end) = (sewn[n - 2].1, sewn[n - 1].1);
        if end - b < 0.5 * (b - a) {
            let mid = (a + end) / 2.0;
            sewn[n - 2] = (point_at(mid), mid);
        }
    }
    out.extend(sewn.into_iter().map(|(p, _)| p));
}

/// One stitch from `start` along `q` (whose points from `next` on are
/// still ahead): no longer than `step`, and stopping where a straight
/// stitch would pass more than `tol` from a point it skips. Where it
/// ends, and which point is next ahead of there.
fn take_stitch(start: P, q: &[P], next: usize, step: f64, tol: f64) -> (P, usize) {
    use std::f64::consts::{PI, TAU};
    // The directions a stitch can still go in and pass within `tol` of
    // every point so far: from `lo` to `hi`, measured from `base`.
    let mut base: Option<f64> = None;
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut prev = start;
    for k in next..q.len() {
        let v = q[k];
        let r = start.dist(v);
        if r <= 1e-9 {
            prev = v;
            continue;
        }
        // Where the way from `prev` (inside the circle `step` round
        // `start`) to `v` leaves that circle.
        let on_circle = || {
            let (d, f) = (v - prev, prev - start);
            let (a, b, c) = (d.dot(d), 2.0 * f.dot(d), f.dot(f) - step * step);
            let root = (b * b - 4.0 * a * c).max(0.0).sqrt();
            let t = if a > 1e-18 { (-b + root) / (2.0 * a) } else { 1.0 };
            prev.lerp(v, t.clamp(0.0, 1.0))
        };
        let ang = (v.y - start.y).atan2(v.x - start.x);
        let b0 = *base.get_or_insert(ang);
        let mut a = ang - b0;
        if a > PI {
            a -= TAU;
        } else if a < -PI {
            a += TAU;
        }
        if a < lo || a > hi {
            // The line leaves the sleeve on its way to `v`: the stitch
            // ends where it does.
            let edge = b0 + if a < lo { lo } else { hi };
            let dir = P::new(edge.cos(), edge.sin());
            let (d, f) = (v - prev, prev - start);
            let den = dir.x * d.y - dir.y * d.x;
            let cut = if den.abs() > 1e-12 {
                prev.lerp(v, ((dir.y * f.x - dir.x * f.y) / den).clamp(0.0, 1.0))
            } else {
                prev
            };
            return if start.dist(cut) > step { (on_circle(), k) } else { (cut, k) };
        }
        if r >= step {
            return (on_circle(), k);
        }
        if r > tol {
            let half = (tol / r).asin();
            lo = lo.max(a - half);
            hi = hi.min(a + half);
        }
        prev = v;
    }
    (q[q.len() - 1], q.len())
}

/// Points along a polyline at a fixed arc-length spacing, with unit tangents.
pub fn sample_by_arclength(pts: &[P], spacing: f64) -> Vec<(P, P)> {
    let total = polyline_length(pts);
    if total < 1e-9 || pts.len() < 2 {
        return Vec::new();
    }
    let n = (total / spacing).round().max(1.0) as usize;
    let step = total / n as f64;
    let mut out = Vec::with_capacity(n + 1);
    let mut seg = 0usize;
    let mut seg_start = 0.0;
    let mut seg_len = pts[0].dist(pts[1]);
    for i in 0..=n {
        let s = (i as f64 * step).min(total);
        while seg + 2 < pts.len() && s > seg_start + seg_len {
            seg_start += seg_len;
            seg += 1;
            seg_len = pts[seg].dist(pts[seg + 1]);
        }
        let t = if seg_len > 1e-12 {
            ((s - seg_start) / seg_len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p = pts[seg].lerp(pts[seg + 1], t);
        out.push((p, (pts[seg + 1] - pts[seg]).norm()));
    }
    out
}

/// 2D affine transform `[a b c d e f]` in SVG order: x' = a·x + c·y + e, y' = b·x + d·y + f.
pub type Affine = [f64; 6];

pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a · b`: apply `b` first, then `a`.
pub fn affine_mul(a: Affine, b: Affine) -> Affine {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub fn affine_inv(m: Affine) -> Option<Affine> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

pub fn affine_apply(m: Affine, p: P) -> P {
    P::new(
        m[0] * p.x + m[2] * p.y + m[4],
        m[1] * p.x + m[3] * p.y + m[5],
    )
}

pub fn translation(d: P) -> Affine {
    [1.0, 0.0, 0.0, 1.0, d.x, d.y]
}

/// Scale by (sx, sy) around `c`.
pub fn scale_about(c: P, sx: f64, sy: f64) -> Affine {
    [sx, 0.0, 0.0, sy, c.x - sx * c.x, c.y - sy * c.y]
}

/// Rotate by `deg` (clockwise on screen, since +y is down) around `c`.
pub fn rotate_about(c: P, deg: f64) -> Affine {
    let (s, co) = deg.to_radians().sin_cos();
    [
        co,
        s,
        -s,
        co,
        c.x - co * c.x + s * c.y,
        c.y - s * c.x - co * c.y,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that are the same every run.
    fn noise(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    #[test]
    fn rings_banded_by_height_say_what_point_inside_says() {
        let mut seed = 7;
        for case in 0..60 {
            // A few rings, some crossing themselves and one another, with
            // tall edges, level ones and points at the same height.
            let rings: Vec<Polyline> = (0..1 + case % 3)
                .map(|_| {
                    let n = 3 + (noise(&mut seed) * if case % 4 == 0 { 400.0 } else { 12.0 }) as usize;
                    let (cx, cy) = (noise(&mut seed) * 300.0, noise(&mut seed) * 300.0);
                    (0..n)
                        .map(|k| {
                            let a = k as f64 / n as f64 * std::f64::consts::TAU * if case % 5 == 0 { 2.0 } else { 1.0 };
                            let r = 40.0 + noise(&mut seed) * 160.0;
                            let p = P::new(cx + r * a.cos(), cy + r * a.sin());
                            // (Some on whole numbers: level edges, and
                            // points the same height as a corner.)
                            if case % 2 == 0 { P::new(p.x.round(), (p.y / 20.0).round() * 20.0) } else { p }
                        })
                        .collect()
                })
                .collect();
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                let banded = Banded::new(&rings, rule);
                let b = banded.bounds;
                let ask = |p: P| {
                    let within = p.x >= b.min.x && p.x <= b.max.x && p.y >= b.min.y && p.y <= b.max.y;
                    assert_eq!(banded.inside(p), within && point_inside(&rings, rule, p), "case {case} at {p:?}");
                };
                for _ in 0..400 {
                    let p = P::new(
                        b.min.x - 20.0 + noise(&mut seed) * (b.width() + 40.0),
                        b.min.y - 20.0 + noise(&mut seed) * (b.height() + 40.0),
                    );
                    ask(p);
                    ask(P::new(p.x.round(), (p.y / 20.0).round() * 20.0));
                }
                // At the rings' own points, and their top and bottom.
                for &p in rings.iter().flatten() {
                    ask(p);
                    ask(P::new(p.x - 1.0, p.y));
                }
                ask(b.min);
                ask(b.max);
            }
        }
        // Nothing to be inside of.
        assert!(!Banded::new(&[], FillRule::NonZero).inside(P::new(0.0, 0.0)));
        assert!(!Banded::new(&[vec![P::new(0.0, 0.0), P::new(5.0, 0.0), P::new(9.0, 0.0)]], FillRule::NonZero).inside(P::new(5.0, 0.0)));
    }
}
