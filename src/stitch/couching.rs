//! Couching: yarn laid on the cloth and held down by the needle thread, as
//! Brother's Stellaire and Luminaire sew it with the embroidery couching
//! foot "Y". The yarn comes out of a hole in the foot beside the needle,
//! so it lies wherever the needle has been; the stitch only has to hold it.
//!
//! Brother's couching stitch is a row of small triangles, each pointing
//! the way the line is sewn. The needle goes back from the triangle's
//! point to one corner of its base, across the yarn to the other corner,
//! forward to the point again, and then straight on along the line to the
//! next triangle's point, never touching the line where a base crosses
//! it. Only one stitch of each goes backward: stitches that go back over
//! the yarn catch on the foot.
//!
//! ```text
//!        BL          BL
//!        |\          |\
//!   ---- |  A ------ |  A ---->  the way it's sewn
//!        |/          |/
//!        BR          BR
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
/// the first one's point and on from the last. From one point to the
/// next is always one straight stitch, round bends too. The triangles are spread so the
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
        let (b, a) = (m.point(s), m.point(s + len));
        // To this triangle's point: running stitch from the start, then
        // one straight stitch from the last point, even round a bend:
        // points between would let the yarn bunch up under the foot.
        if k == 0 {
            run(&mut out, &m, here, s + len);
        } else {
            out.push(a);
        }
        let side = (a - b).norm().perp() * half;
        out.extend([b + side, b - side, a]);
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

/// The way the yarn goes to fill a shape (couching with `border=0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sequence {
    /// Round and round, following the outline.
    #[default]
    Spiral,
    /// Back and forth in straight rows.
    Zigzag,
}

impl Sequence {
    pub fn name(self) -> &'static str {
        match self {
            Sequence::Spiral => "spiral",
            Sequence::Zigzag => "zigzag",
        }
    }

    pub fn parse(s: &str) -> Option<Sequence> {
        match s {
            "spiral" => Some(Sequence::Spiral),
            "zigzag" | "rows" => Some(Sequence::Zigzag),
            _ => None,
        }
    }
}

/// Where the yarn starts filling a shape: a spiral at its edge or its
/// center, zigzag rows at a corner (of the rows, as they're turned).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Start {
    #[default]
    Edge,
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// Zigzag rows from whichever corner lays the least yarn between the
    /// shape's parts.
    Auto,
}

impl Start {
    pub fn name(self) -> &'static str {
        match self {
            Start::Edge => "edge",
            Start::Center => "center",
            Start::TopLeft => "tl",
            Start::TopRight => "tr",
            Start::BottomLeft => "bl",
            Start::BottomRight => "br",
            Start::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Start> {
        match s {
            "edge" | "out" | "outside" => Some(Start::Edge),
            "center" | "centre" | "in" | "inside" => Some(Start::Center),
            "tl" => Some(Start::TopLeft),
            "tr" => Some(Start::TopRight),
            "bl" => Some(Start::BottomLeft),
            "br" => Some(Start::BottomRight),
            "auto" => Some(Start::Auto),
            _ => None,
        }
    }

    /// As a spiral starts: at the center or (from a corner too) the edge.
    pub fn spiral_from_center(self) -> bool {
        self == Start::Center
    }

    /// As zigzag rows start: the corner, or Auto (also for the edge or
    /// center).
    pub fn corner(self) -> Start {
        match self {
            Start::Edge | Start::Center => Start::Auto,
            c => c,
        }
    }
}

/// How the yarn fills a shape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FillOrder {
    pub sequence: Sequence,
    pub start: Start,
    /// It ends where it started: the rows (or rings) are sewn every other
    /// one on the way out and the ones between on the way back.
    pub back: bool,
    /// Zigzag rows' angle, radians (as a fill's).
    pub angle: f64,
}

/// Lines of yarn that fill a shape `gap` apart, round and round inward
/// from the edge (see [`fill_lines_in`]); with them, the parts too narrow
/// to have a row (see [`narrow_parts`]).
pub fn fill_lines(rings: &[Polyline], rule: FillRule, gap: f64) -> (Vec<Polyline>, Vec<(Vec<Polyline>, bool)>) {
    (fill_lines_in(rings, rule, gap, &FillOrder::default()), narrow_parts(rings, rule, gap))
}

/// The parts of a shape too narrow to have a row of yarn `gap` wide (a
/// bar, a thin arm), each as rings, and whether it's a whole part of the
/// shape (or only an end of a wider part that the rows came short of).
pub fn narrow_parts(rings: &[Polyline], rule: FillRule, gap: f64) -> Vec<(Vec<Polyline>, bool)> {
    let gap = gap.max(1.0);
    let outer = outer_rows(rings, rule, gap);
    // What the outermost rows, as wide as they are, don't come to.
    let rowed = (!outer.is_empty()).then(|| boolean::offset(&outer, FillRule::EvenOdd, gap * 0.5 + 1.0));
    boolean::parts(rings, rule)
        .into_iter()
        .flat_map(|part| {
            let inside = |p: &P| crate::geom::point_inside(&part, FillRule::EvenOdd, *p);
            if !outer.iter().flatten().any(inside) {
                return vec![(part, true)];
            }
            let bare = boolean::difference(&part, FillRule::EvenOdd, rowed.as_deref().unwrap_or_default());
            boolean::parts(&bare, FillRule::EvenOdd).into_iter().map(|p| (p, false)).collect()
        })
        .collect()
}

/// A spiral's outermost rows, half a gap in: none where a part is too
/// thin for a row a gap long.
fn outer_rows(rings: &[Polyline], rule: FillRule, gap: f64) -> Vec<Polyline> {
    clean(boolean::offset(rings, rule, -gap * 0.5), gap)
        .into_iter()
        .filter(|r| boolean::ring_area(r).abs() > gap * gap)
        .collect()
}

/// [`narrow_parts`] of a shape filled with `lines` in zigzag rows, by what
/// those came to: rows straight across an arm not much wider than one are
/// too short to lay (a letter T's stem, its rows level), though round its
/// edge there'd be room for them.
pub fn narrow_parts_of_rows(rings: &[Polyline], rule: FillRule, gap: f64, lines: &[Polyline]) -> Vec<(Vec<Polyline>, bool)> {
    let gap = gap.max(1.0);
    // Where the shape is too narrow for a row across it: what's left of it
    // once it's shrunk and grown back. (A row short of `LEAST_ROW` isn't
    // laid: see `zigzag_lines`.)
    let half = gap * (1.0 + LEAST_ROW) * 0.5 + 0.5;
    let wide = boolean::offset(&boolean::offset(rings, rule, -half), FillRule::EvenOdd, half + 0.5);
    let box_of = |r: &[Polyline]| {
        let mut b = crate::geom::Bounds::empty();
        r.iter().flatten().for_each(|&p| b.add(p));
        b
    };
    let mut out = Vec::new();
    for part in boolean::parts(rings, rule) {
        let inside = |p: &P| crate::geom::point_inside(&part, FillRule::EvenOdd, *p);
        if !lines.iter().flatten().any(inside) {
            out.push((part, true));
            continue;
        }
        for thin in boolean::parts(&boolean::difference(&part, FillRule::EvenOdd, &wide), FillRule::EvenOdd) {
            let b = box_of(&thin);
            // (A corner of a wide part, not an arm.)
            if b.width().hypot(b.height()) < gap * 2.0 {
                continue;
            }
            // Less what the rows near it cover, and the yarn on its way
            // between two of them: along one side of an arm it's laid in
            // the arm, so it counts as far as the other side.
            let near = |a: P, c: P| {
                a.x.min(c.x) < b.max.x + gap
                    && a.x.max(c.x) > b.min.x - gap
                    && a.y.min(c.y) < b.max.y + gap
                    && a.y.max(c.y) > b.min.y - gap
            };
            let rows: Vec<(Vec<Polyline>, FillRule)> = lines
                .iter()
                .flat_map(|l| l.windows(2))
                .filter(|w| near(w[0], w[1]))
                .map(|w| (boolean::brush_area(w, gap * (1.0 + LEAST_ROW * 2.0) + 2.0), FillRule::NonZero))
                .collect();
            let bare = if rows.is_empty() {
                thin
            } else {
                boolean::difference(&thin, FillRule::EvenOdd, &boolean::union(&rows))
            };
            out.extend(boolean::parts(&bare, FillRule::EvenOdd).into_iter().map(|p| (p, false)));
        }
    }
    out
}

/// Lines of yarn that fill a shape, rows `gap` apart, the outer ones half
/// a gap inside the edge, in as few lines as they can be (each line is a
/// machine stop): where the shape parts, or a row can't be reached from
/// the one before without leaving it, a new line starts.
///
/// A spiral is rings following the outline, each led on to the next with
/// a short step across, from the edge in or the center out. Zigzag is
/// straight rows at `order.angle`, back and forth from a corner. Either,
/// with `order.back`, is sewn every other row out and the rows between
/// back, so it ends beside where it started (zigzag rows are spread to an
/// even number of them, so it ends on the same side).
pub fn fill_lines_in(rings: &[Polyline], rule: FillRule, gap: f64, order: &FillOrder) -> Vec<Polyline> {
    let gap = gap.max(1.0);
    match order.sequence {
        Sequence::Spiral => spiral_lines(rings, rule, gap, order.start.spiral_from_center(), order.back),
        Sequence::Zigzag => match order.start.corner() {
            Start::Auto => [Start::TopLeft, Start::TopRight, Start::BottomLeft, Start::BottomRight]
                .into_iter()
                .map(|c| zigzag_lines(rings, rule, gap, c, order.back, order.angle))
                .min_by(|a, b| between(&a.0, a.1).total_cmp(&between(&b.0, b.1)))
                .map(|(l, _)| l)
                .unwrap_or_default(),
            c => zigzag_lines(rings, rule, gap, c, order.back, order.angle).0,
        },
    }
}

/// How much yarn of `lines` isn't rows (`rows` long in all): what's laid
/// between parts, over or under rows, and each machine stop as a lot.
fn between(lines: &[Polyline], rows: f64) -> f64 {
    let all: f64 = lines.iter().map(|l| l.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
    (all - rows).max(0.0) + lines.len().saturating_sub(1) as f64 * 1e6
}

/// `seq` sewn every other one going and the ones between coming back:
/// 0, 2, 4, … then … 5, 3, 1.
fn out_and_back<T: Clone>(seq: &[T]) -> Vec<T> {
    let mut out: Vec<T> = seq.iter().step_by(2).cloned().collect();
    let back: Vec<T> = seq.iter().skip(1).step_by(2).cloned().collect();
    out.extend(back.into_iter().rev());
    out
}

/// Ways for the yarn between two places inside a shape: straight where
/// that stays inside, else along the edge (half a gap in) the shorter way
/// round, as the machine's own couching designs go from one part of a
/// letter to the next without a stop.
struct Router<'a> {
    rings: &'a [Polyline],
    rule: FillRule,
    step: f64,
    edge: Vec<Polyline>,
    depth: Option<&'a Depth>,
}

impl<'a> Router<'a> {
    fn new(rings: &'a [Polyline], rule: FillRule, gap: f64) -> Router<'a> {
        let edge = boolean::offset(rings, rule, -gap * 0.5)
            .into_iter()
            .map(|mut r| {
                if r.len() > 1 && r[0].dist(r[r.len() - 1]) < 1e-6 {
                    r.pop();
                }
                r
            })
            .filter(|r| r.len() >= 3)
            .collect();
        Router { rings, rule, step: gap * 0.25, edge, depth: None }
    }

    /// Going round the inside, where it must, through the middle of the
    /// strokes on `depth`, not along the edge over the outermost row.
    fn through(mut self, depth: &'a Depth) -> Router<'a> {
        self.depth = Some(depth);
        self
    }

    fn inside(&self, a: P, b: P) -> bool {
        segment_inside(self.rings, self.rule, a, b, self.step)
    }

    /// The way from `a` to `b`, `a` left out; none where there's none
    /// inside the shape.
    fn way(&self, a: P, b: P) -> Option<Polyline> {
        if a.dist(b) < 1e-9 {
            return Some(Vec::new());
        }
        if self.inside(a, b) {
            return Some(vec![b]);
        }
        if let Some(w) = self.depth.and_then(|d| d.way(a, b, |p, q| self.inside(p, q))) {
            return Some(w);
        }
        let mut best: Option<(f64, Polyline)> = None;
        for r in &self.edge {
            let (i, pa) = nearest_on_ring(r, a);
            let (j, pb) = nearest_on_ring(r, b);
            if !self.inside(a, pa) || !self.inside(pb, b) {
                continue;
            }
            for forward in [true, false] {
                let mut w = along(r, i, pa, j, pb, forward);
                w.push(b);
                let len = a.dist(w[0]) + w.windows(2).map(|s| s[0].dist(s[1])).sum::<f64>();
                if best.as_ref().is_none_or(|(l, _)| len < *l) {
                    best = Some((len, w));
                }
            }
        }
        best.map(|(_, mut w)| {
            w.dedup_by(|x, y| x.dist(*y) < 1e-6);
            if w.first().is_some_and(|f| f.dist(a) < 1e-6) {
                w.remove(0);
            }
            w
        })
    }

    /// How long [`Router::way`] is; none where there's none.
    fn cost(&self, a: P, b: P) -> Option<f64> {
        let w = self.way(a, b)?;
        let mut here = a;
        let mut len = 0.0;
        for q in w {
            len += here.dist(q);
            here = q;
        }
        Some(len)
    }
}

/// Along the closed ring `r` from `pa` (on its segment `i`) to `pb` (on
/// `j`), forward or back, both ends included.
fn along(r: &[P], i: usize, pa: P, j: usize, pb: P, forward: bool) -> Polyline {
    let n = r.len();
    let mut out = vec![pa];
    if i == j {
        let (da, db) = (r[i].dist(pa), r[i].dist(pb));
        if (forward && db >= da) || (!forward && db <= da) {
            out.push(pb);
            return out;
        }
    }
    if forward {
        let mut k = (i + 1) % n;
        loop {
            out.push(r[k]);
            if k == j {
                break;
            }
            k = (k + 1) % n;
        }
    } else {
        let mut k = i;
        loop {
            out.push(r[k]);
            if k == (j + 1) % n {
                break;
            }
            k = (k + n - 1) % n;
        }
    }
    out.push(pb);
    out
}

/// Lines being made: the yarn goes on from where it is along `router`'s
/// ways, and a new line (a machine stop) starts only where there's none.
struct Lines<'r, 'a> {
    router: &'r Router<'a>,
    lines: Vec<Polyline>,
    line: Polyline,
}

impl<'r, 'a> Lines<'r, 'a> {
    fn new(router: &'r Router<'a>) -> Self {
        Lines { router, lines: Vec::new(), line: Vec::new() }
    }

    fn here(&self) -> Option<P> {
        self.line.last().copied()
    }

    /// On to `p`, the way inside the shape.
    fn go(&mut self, p: P) {
        match self.here() {
            None => self.line.push(p),
            Some(h) => match self.router.way(h, p) {
                Some(w) => self.line.extend(w),
                None => {
                    self.lines.push(std::mem::take(&mut self.line));
                    self.line.push(p);
                }
            },
        }
    }

    /// Along `pts` (from the first, which the yarn is taken to).
    fn sew(&mut self, pts: &[P]) {
        let Some((&first, rest)) = pts.split_first() else {
            return;
        };
        self.go(first);
        for &q in rest {
            if self.here().is_none_or(|h| h.dist(q) > 1e-6) {
                self.line.push(q);
            }
        }
    }

    fn done(mut self) -> Vec<Polyline> {
        self.lines.push(self.line);
        self.lines.retain(|l| l.len() >= 2);
        self.lines
    }
}

/// `rs` without a closing point repeated, and only rings with room in
/// them.
fn clean(rs: Vec<Polyline>, gap: f64) -> Vec<Polyline> {
    rs.into_iter()
        .map(|mut r| {
            if r.len() > 1 && r[0].dist(r[r.len() - 1]) < 1e-6 {
                r.pop();
            }
            r
        })
        .filter(|r| r.len() >= 3 && boolean::ring_area(r).abs() > gap * gap * 0.25)
        .collect()
}

/// `rs` as separate parts: each outer ring with the holes in it.
fn parts(rs: Vec<Polyline>) -> Vec<Vec<Polyline>> {
    let inside = |a: &Polyline, b: &Polyline| crate::geom::winding(std::slice::from_ref(b), a[0]) != 0;
    let depth: Vec<usize> = (0..rs.len())
        .map(|i| (0..rs.len()).filter(|&j| j != i && inside(&rs[i], &rs[j])).count())
        .collect();
    let outers: Vec<usize> = (0..rs.len()).filter(|&i| depth[i] % 2 == 0).collect();
    let mut out: Vec<Vec<Polyline>> = outers.iter().map(|&i| vec![rs[i].clone()]).collect();
    for i in (0..rs.len()).filter(|&i| depth[i] % 2 == 1) {
        if let Some(k) = (0..outers.len())
            .filter(|&k| depth[outers[k]] + 1 == depth[i] && inside(&rs[i], &rs[outers[k]]))
            .min_by(|&a, &b| {
                boolean::ring_area(&rs[outers[a]]).abs().total_cmp(&boolean::ring_area(&rs[outers[b]]).abs())
            })
        {
            out[k].push(rs[i].clone());
        }
    }
    out
}

/// A spiral fill's depth field on a grid: how far in from the edge each
/// point is, counted so that a ring every `gap` of it is a row of yarn.
/// Where the shape is wide that's just the distance to the edge. In a
/// stroke that isn't a whole number of pairs of rows wide, the rows past
/// the first are squeezed a little closer (or, by less, spread) so the two
/// sides of the innermost ring meet a row apart in its middle: neither a
/// bare strip left there nor one side laid on the other.
struct Depth {
    x0: f64,
    y0: f64,
    h: f64,
    nx: usize,
    ny: usize,
    gap: f64,
    u: Vec<f64>,
    dist: Vec<f64>,
}

/// One dimension of the squared distance transform (Felzenszwalb and
/// Huttenlocher): `f` in place, with `v`, `z` and `d` for room.
fn edt_1d(f: &mut [f64], v: &mut Vec<usize>, z: &mut Vec<f64>, d: &mut Vec<f64>) {
    let n = f.len();
    v.clear();
    z.clear();
    d.clear();
    d.extend_from_slice(f);
    let big = 1e20;
    let mut k = 0usize;
    v.push(0);
    z.push(-big);
    z.push(big);
    for q in 1..n {
        if f[q] >= big {
            continue;
        }
        if d[v[0]] >= big {
            v[0] = q;
            continue;
        }
        loop {
            let p = v[k];
            let s = ((d[q] + (q * q) as f64) - (d[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64));
            if s <= z[k] && k > 0 {
                k -= 1;
                v.truncate(k + 1);
                z.truncate(k + 2);
                continue;
            }
            if s <= z[k] {
                v[0] = q;
                z[1] = big;
                break;
            }
            k += 1;
            v.truncate(k);
            v.push(q);
            z.truncate(k);
            z.push(s);
            z.push(big);
            break;
        }
    }
    if d[v[0]] >= big {
        return;
    }
    let mut k = 0usize;
    for (q, out) in f.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        let dq = q as f64 - p as f64;
        *out = dq * dq + d[p];
    }
}

impl Depth {
    fn of(rings: &[Polyline], rule: FillRule, gap: f64) -> Option<Depth> {
        let pts = rings.iter().flatten();
        let (mut lo, mut hi) = (P::new(f64::INFINITY, f64::INFINITY), P::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
        for p in pts {
            lo = P::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = P::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        if !(hi.x > lo.x && hi.y > lo.y) {
            return None;
        }
        let (w, ht) = (hi.x - lo.x, hi.y - lo.y);
        let h = (gap / 6.0).max((w * ht / 2.0e6).sqrt());
        let nx = (w / h).ceil() as usize + 6;
        let ny = (ht / h).ceil() as usize + 6;
        let x0 = lo.x - 3.0 * h;
        let y0 = lo.y - 3.0 * h;
        let at = |i: usize, j: usize| j * nx + i;
        let big = 1e20;
        // Inside or not, at each cell's middle.
        let mut f = vec![0.0; nx * ny];
        for j in 0..ny {
            let y = y0 + (j as f64 + 0.5) * h;
            for (a, b) in spans(rings, rule, y) {
                let i0 = ((a - x0) / h - 0.5).ceil().max(0.0) as usize;
                let i1 = (((b - x0) / h - 0.5).floor() as isize).min(nx as isize - 1);
                let mut i = i0;
                while (i as isize) <= i1 {
                    f[at(i, j)] = big;
                    i += 1;
                }
            }
        }
        let inside: Vec<bool> = f.iter().map(|&v| v > 0.0).collect();
        // Distance to the nearest cell outside, squared, in cells.
        let (mut v, mut z, mut d) = (Vec::new(), Vec::new(), Vec::new());
        let mut col = vec![0.0; ny];
        for i in 0..nx {
            for j in 0..ny {
                col[j] = f[at(i, j)];
            }
            edt_1d(&mut col, &mut v, &mut z, &mut d);
            for j in 0..ny {
                f[at(i, j)] = col[j];
            }
        }
        for j in 0..ny {
            edt_1d(&mut f[j * nx..(j + 1) * nx], &mut v, &mut z, &mut d);
        }
        // To the edge itself, which is half a cell nearer.
        let dist: Vec<f64> = f
            .iter()
            .zip(&inside)
            .map(|(&s, &inn)| if inn { (s.sqrt() - 0.5).max(0.0) * h } else { 0.0 })
            .collect();
        // How wide the stroke each point is in is: half of it, the depth
        // of the ridge up the steepest way from there.
        let mut order: Vec<usize> = (0..nx * ny).filter(|&c| inside[c]).collect();
        order.sort_unstable_by(|&a, &b| dist[b].total_cmp(&dist[a]));
        let mut half = vec![0.0; nx * ny];
        for &c in &order {
            let (i, j) = ((c % nx) as isize, (c / nx) as isize);
            let mut best = (0.5, usize::MAX);
            for (di, dj) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= nx as isize || b >= ny as isize {
                    continue;
                }
                let n = at(a as usize, b as usize);
                if !inside[n] {
                    continue;
                }
                let step = if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 } * h;
                let rise = (dist[n] - dist[c]) / step;
                if rise > best.0 {
                    best = (rise, n);
                }
            }
            half[c] = if best.1 == usize::MAX { dist[c] + h * 0.5 } else { half[best.1] };
        }
        let mut u: Vec<f64> = (0..nx * ny)
            .map(|c| if inside[c] { squeezed(dist[c], half[c], gap) } else { -h })
            .collect();
        // Smoothed a little, where the steepest ways part.
        for _ in 0..2 {
            let prev = u.clone();
            for j in 1..ny - 1 {
                for i in 1..nx - 1 {
                    let c = at(i, j);
                    if !inside[c] {
                        continue;
                    }
                    let (mut s, mut n) = (0.0, 0.0);
                    for dj in 0..3 {
                        for di in 0..3 {
                            let q = at(i + di - 1, j + dj - 1);
                            if inside[q] {
                                s += prev[q];
                                n += 1.0;
                            }
                        }
                    }
                    u[c] = s / n;
                }
            }
        }
        Some(Depth { x0, y0, h, nx, ny, gap, u, dist })
    }

    /// The cell nearest `p` that's inside.
    fn cell(&self, p: P) -> Option<usize> {
        let (nx, ny) = (self.nx as isize, self.ny as isize);
        let ci = ((p.x - self.x0) / self.h - 0.5).round() as isize;
        let cj = ((p.y - self.y0) / self.h - 0.5).round() as isize;
        let mut best: Option<(isize, usize)> = None;
        for r in 0..4isize {
            for dj in -r..=r {
                for di in -r..=r {
                    let (i, j) = (ci + di, cj + dj);
                    if i < 0 || j < 0 || i >= nx || j >= ny {
                        continue;
                    }
                    let c = (j * nx + i) as usize;
                    if self.dist[c] > 0.0 && best.is_none_or(|(d, _)| di * di + dj * dj < d) {
                        best = Some((di * di + dj * dj, c));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(_, c)| c)
    }

    /// The way from `a` to `b` inside, through the middle of the strokes
    /// rather than near the edge, `a` left out; straightened where
    /// `straight` says a line between two of its points stays inside.
    fn way(&self, a: P, b: P, straight: impl Fn(P, P) -> bool) -> Option<Polyline> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let (from, to) = (self.cell(a)?, self.cell(b)?);
        let nx = self.nx;
        let n = self.dist.len();
        let mut cost = vec![f64::INFINITY; n];
        let mut prev = vec![usize::MAX; n];
        let mut heap = BinaryHeap::new();
        // Near the edge costs more: the way keeps in from the outer rows.
        let weight = |c: usize| 1.0 + 4.0 * (1.0 - self.dist[c] / (1.5 * self.gap)).max(0.0);
        cost[from] = 0.0;
        heap.push(Reverse((0u64, from)));
        let key = |v: f64| (v * 1e6) as u64;
        while let Some(Reverse((k, c))) = heap.pop() {
            if c == to {
                break;
            }
            if k > key(cost[c]) {
                continue;
            }
            let (i, j) = ((c % nx) as isize, (c / nx) as isize);
            for (di, dj) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (a2, b2) = (i + di, j + dj);
                if a2 < 0 || b2 < 0 || a2 >= nx as isize || b2 >= self.ny as isize {
                    continue;
                }
                let q = b2 as usize * nx + a2 as usize;
                if self.dist[q] <= 0.0 {
                    continue;
                }
                let step = if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
                let c2 = cost[c] + step * 0.5 * (weight(c) + weight(q));
                if c2 < cost[q] {
                    cost[q] = c2;
                    prev[q] = c;
                    heap.push(Reverse((key(c2), q)));
                }
            }
        }
        if prev[to] == usize::MAX && to != from {
            return None;
        }
        let pos = |c: usize| P::new(self.x0 + ((c % nx) as f64 + 0.5) * self.h, self.y0 + ((c / nx) as f64 + 0.5) * self.h);
        let mut cells = vec![to];
        while let Some(&c) = cells.last() {
            if c == from {
                break;
            }
            cells.push(prev[c]);
        }
        cells.reverse();
        let mut pts: Vec<P> = vec![a];
        pts.extend(cells.iter().map(|&c| pos(c)));
        pts.push(b);
        let pts = crate::design::simplify_line(&pts, self.gap * 0.3);
        // Straight where it can be.
        let mut out = Vec::new();
        let mut k = 0;
        while k + 1 < pts.len() {
            let mut far = k + 1;
            while far + 1 < pts.len() && straight(pts[k], pts[far + 1]) {
                far += 1;
            }
            out.push(pts[far]);
            k = far;
        }
        Some(out)
    }

    /// The closed lines where the depth is `level`.
    fn rings_at(&self, level: f64) -> Vec<Polyline> {
        let (nx, ny, h) = (self.nx, self.ny, self.h);
        let val = |i: usize, j: usize| self.u[j * nx + i] - level;
        let pos = |i: usize, j: usize| P::new(self.x0 + (i as f64 + 0.5) * h, self.y0 + (j as f64 + 0.5) * h);
        // Edges by key: horizontal (i, j)-(i+1, j) is 2*(j*nx+i), vertical
        // (i, j)-(i, j+1) is 2*(j*nx+i)+1.
        let cross = |k: usize| -> P {
            let c = k / 2;
            let (i, j) = (c % nx, c / nx);
            let (i2, j2) = if k % 2 == 0 { (i + 1, j) } else { (i, j + 1) };
            let (a, b) = (val(i, j), val(i2, j2));
            let t = (a / (a - b)).clamp(0.0, 1.0);
            pos(i, j).lerp(pos(i2, j2), t)
        };
        let mut next: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        // (Where they begin, in the order found: a ring starts at the same
        // place every time, where the map's own order is any.)
        let mut starts = Vec::new();
        for j in 0..ny - 1 {
            for i in 0..nx - 1 {
                let v = [val(i, j), val(i + 1, j), val(i + 1, j + 1), val(i, j + 1)];
                let idx = (v[0] > 0.0) as u8 | ((v[1] > 0.0) as u8) << 1 | ((v[2] > 0.0) as u8) << 2 | ((v[3] > 0.0) as u8) << 3;
                if idx == 0 || idx == 15 {
                    continue;
                }
                let top = 2 * (j * nx + i);
                let right = 2 * (j * nx + i + 1) + 1;
                let bottom = 2 * ((j + 1) * nx + i);
                let left = 2 * (j * nx + i) + 1;
                // Each from edge to edge, with the inside on one side.
                let mid = (v[0] + v[1] + v[2] + v[3]) * 0.25;
                let segs: &[(usize, usize)] = match idx {
                    1 => &[(left, top)],
                    2 => &[(top, right)],
                    3 => &[(left, right)],
                    4 => &[(right, bottom)],
                    5 => {
                        if mid > 0.0 {
                            &[(left, bottom), (right, top)]
                        } else {
                            &[(left, top), (right, bottom)]
                        }
                    }
                    6 => &[(top, bottom)],
                    7 => &[(left, bottom)],
                    8 => &[(bottom, left)],
                    9 => &[(bottom, top)],
                    10 => {
                        if mid > 0.0 {
                            &[(top, left), (bottom, right)]
                        } else {
                            &[(top, right), (bottom, left)]
                        }
                    }
                    11 => &[(bottom, right)],
                    12 => &[(right, left)],
                    13 => &[(right, top)],
                    14 => &[(top, left)],
                    _ => &[],
                };
                for &(a, b) in segs {
                    next.insert(a, b);
                    starts.push(a);
                }
            }
        }
        let mut out = Vec::new();
        for k0 in starts {
            if !next.contains_key(&k0) {
                continue;
            }
            let mut line = Vec::new();
            let mut k = k0;
            while let Some(n) = next.remove(&k) {
                line.push(cross(k));
                k = n;
            }
            if line.len() >= 3 {
                line.push(line[0]);
                let mut r = crate::design::simplify_line(&line, h * 0.2);
                r.pop();
                if boolean::ring_area(&r) < 0.0 {
                    r.reverse();
                }
                out.push(r);
            }
        }
        out
    }
}

/// Depth `d` counted in rows, in a stroke `half` of its width wide: the
/// first row half a gap in, the rest closer together where that makes the
/// innermost ring's sides meet a row apart.
fn squeezed(d: f64, half: f64, gap: f64) -> f64 {
    let g2 = gap * 0.5;
    if d <= g2 {
        return d;
    }
    if half <= g2 * 1.05 {
        return g2 + (d - g2) * 20.0;
    }
    let r = half / gap;
    // Rings across it: as many as keep the rows no more than a tenth
    // further apart than a gap, eased between whole numbers.
    let want = (r - 0.5) / 1.1 + 0.5;
    let k = want.floor() + ((want - want.floor()) / 0.2).clamp(0.0, 1.0);
    let k = k.max(1.0);
    let s = (half - g2) / (k - 0.5);
    // Wide parts keep the gap as it is.
    let wide = ((r - 3.0) / 2.0).clamp(0.0, 1.0);
    let s = s + (gap - s) * wide;
    g2 + (d - g2) * gap / s
}

/// A spiral's part at one depth: its rings (one round it, and one round
/// each hole), and the parts further in.
struct Round {
    rings: Vec<Polyline>,
    inner: Vec<Round>,
}

/// [`fill_lines_in`] with zigzag rows that follow `line` (laid across the
/// shape, as a fill's rows can), round its bends; a spiral, which follows
/// the outline, takes no line.
pub fn fill_lines_along(rings: &[Polyline], rule: FillRule, gap: f64, order: &FillOrder, line: &[P]) -> Vec<Polyline> {
    if order.sequence != Sequence::Zigzag {
        return fill_lines_in(rings, rule, gap, order);
    }
    let Some((straight, angle, back)) = crate::stitch::fill::straightened_by(rings, line) else {
        return fill_lines_in(rings, rule, gap, order);
    };
    let there = FillOrder { angle, ..*order };
    // Taken back in short steps, as a straight step there is a curve here.
    let step = gap * 0.5;
    fill_lines_in(&straight, rule, gap, &there)
        .into_iter()
        .map(|l| {
            let mut out: Polyline = Vec::with_capacity(l.len() * 2);
            for w in l.windows(2) {
                let n = (w[0].dist(w[1]) / step).ceil().max(1.0) as usize;
                out.extend((0..n).map(|k| back(w[0].lerp(w[1], k as f64 / n as f64))));
            }
            if let Some(&q) = l.last() {
                out.push(back(q));
            }
            crate::design::simplify_line(&out, gap * 0.05)
        })
        .collect()
}

/// The part of `line` from `s0` to `s1` along it.
fn cut(line: &[P], s0: f64, s1: f64) -> Polyline {
    let mut out = Vec::new();
    let mut s = 0.0;
    for w in line.windows(2) {
        let l = w[0].dist(w[1]);
        let (a, b) = (s, s + l);
        if b >= s0 && a <= s1 {
            let t0 = ((s0 - a) / l.max(1e-12)).clamp(0.0, 1.0);
            let t1 = ((s1 - a) / l.max(1e-12)).clamp(0.0, 1.0);
            let p0 = w[0].lerp(w[1], t0);
            if out.last().is_none_or(|q: &P| q.dist(p0) > 1e-9) {
                out.push(p0);
            }
            out.push(w[0].lerp(w[1], t1));
        }
        s = b;
    }
    out
}

/// How far along `line` its point nearest `p` is, and that point.
fn along_to(line: &[P], p: P) -> (f64, P) {
    let mut best = (f64::INFINITY, 0.0, p);
    let mut s = 0.0;
    for w in line.windows(2) {
        let d = w[1] - w[0];
        let l = d.len();
        let t = if l < 1e-12 { 0.0 } else { ((p - w[0]).dot(d) / (l * l)).clamp(0.0, 1.0) };
        let q = w[0] + d * t;
        if q.dist(p) < best.0 {
            best = (q.dist(p), s + l * t, q);
        }
        s += l;
    }
    (best.1, best.2)
}

impl Round {
    /// The way in to its deepest part (the biggest of those): which part
    /// further in at each depth, and that part.
    fn deepest(&self) -> (Vec<usize>, &Round) {
        let mut best: Option<(usize, f64, Vec<usize>, &Round)> = None;
        for (k, r) in self.inner.iter().enumerate() {
            let (mut way, leaf) = r.deepest();
            way.insert(0, k);
            let key = (way.len(), boolean::ring_area(&leaf.rings[0]).abs());
            if best.as_ref().is_none_or(|b| (key.0, key.1) > (b.0, b.1)) {
                best = Some((key.0, key.1, way, leaf));
            }
        }
        match best {
            Some((_, _, way, leaf)) => (way, leaf),
            None => (Vec::new(), self),
        }
    }

    /// Its rings in the order they're sewn, from the point nearest where
    /// the yarn is (`here`, left where it ends). Round its ring, stepping
    /// in a row on the way to go round each smaller part further in (and
    /// each hole) and back out to the ring; then, going `inward` (the
    /// parts further in on the way to where it ends), on in. Not going inward, it ends beside
    /// where it began.
    fn sew(&self, here: &mut P, inward: Option<&[usize]>, gap: f64, out: &mut Vec<Polyline>) {
        let ring = &self.rings[0];
        let (i, p) = nearest_on_ring(ring, *here);
        let round = round_from(ring, i, p);
        let total: f64 = round.windows(2).map(|w| w[0].dist(w[1])).sum();
        // Going on in, along `inward`, the way to the deepest part.
        let main = inward.and_then(|w| w.first().copied());
        // It stops a gap short of closing, as a spiral does, unless it's
        // the last.
        let end = if inward.is_some() && main.is_none() || total < gap * 3.0 { total } else { total - gap };
        // Where on the way round it steps in to each other part.
        enum Side<'r> {
            Part(&'r Round),
            Hole(&'r Polyline),
        }
        let mut sides: Vec<(f64, Side)> = Vec::new();
        let closest = |r: &Polyline| -> f64 {
            let mut best = (f64::INFINITY, 0.0);
            for &v in r {
                let (s, q) = along_to(&round, v);
                if q.dist(v) < best.0 {
                    best = (q.dist(v), s);
                }
            }
            best.1
        };
        for (k, part) in self.inner.iter().enumerate() {
            if Some(k) != main {
                sides.push((closest(&part.rings[0]).min(end), Side::Part(part)));
            }
        }
        for hole in &self.rings[1..] {
            sides.push((closest(hole).min(end), Side::Hole(hole)));
        }
        sides.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut from = 0.0;
        for (at, side) in sides {
            let piece = cut(&round, from, at);
            if piece.len() >= 2 {
                out.push(piece);
            }
            let mut there = along_point(&round, at);
            match side {
                Side::Part(part) => part.sew(&mut there, None, gap, out),
                Side::Hole(hole) => {
                    let (j, q) = nearest_on_ring(hole, there);
                    out.push(short_of_end(&round_from(hole, j, q), gap));
                }
            }
            from = at;
        }
        let piece = cut(&round, from, end);
        if piece.len() >= 2 {
            *here = *piece.last().unwrap();
            out.push(piece);
        } else {
            *here = along_point(&round, end);
        }
        if let (Some(m), Some(w)) = (main, inward) {
            self.inner[m].sew(here, Some(&w[1..]), gap, out);
        }
    }
}

/// The point `s` along `line`.
fn along_point(line: &[P], s: f64) -> P {
    cut(line, s, s).first().copied().unwrap_or(line[0])
}

fn spiral_lines(rings: &[Polyline], rule: FillRule, gap: f64, from_center: bool, back: bool) -> Vec<Polyline> {
    let Some(depth) = Depth::of(rings, rule, gap) else {
        return Vec::new();
    };
    let top = depth.u.iter().copied().fold(0.0, f64::max);
    // The parts at each depth, from the edge in, each under the one round it.
    let mut levels: Vec<Vec<Round>> = Vec::new();
    let mut i = 0;
    while (i == 0 || (i as f64 + 0.5) * gap < top) && i < 2000 {
        // (The first exactly half a gap in, where the field is only the
        // distance to the edge: a bar not much wider than a row has one,
        // though the field's grid is too coarse to tell.)
        let found = if i == 0 {
            parts(outer_rows(rings, rule, gap))
        } else {
            parts(clean(depth.rings_at((i as f64 + 0.5) * gap), gap))
        };
        if found.is_empty() {
            break;
        }
        levels.push(found.into_iter().map(|rings| Round { rings, inner: Vec::new() }).collect());
        i += 1;
    }
    while levels.len() > 1 {
        let inner = levels.pop().unwrap();
        let outer = levels.last_mut().unwrap();
        for r in inner {
            let p = r.rings[0][0];
            let k = (0..outer.len())
                .filter(|&k| crate::geom::winding(std::slice::from_ref(&outer[k].rings[0]), p) != 0)
                .min_by(|&a, &b| {
                    boolean::ring_area(&outer[a].rings[0]).abs().total_cmp(&boolean::ring_area(&outer[b].rings[0]).abs())
                })
                .or_else(|| {
                    (0..outer.len()).min_by(|&a, &b| {
                        nearest_on_ring(&outer[a].rings[0], p).1.dist(p).total_cmp(&nearest_on_ring(&outer[b].rings[0], p).1.dist(p))
                    })
                });
            if let Some(k) = k {
                outer[k].inner.push(r);
            }
        }
    }
    let Some(roots) = levels.pop() else {
        return Vec::new();
    };
    let mut here = roots[0].rings[0][0];
    let mut rounds: Vec<Polyline> = Vec::new();
    let mut left: Vec<&Round> = roots.iter().collect();
    while !left.is_empty() {
        let near = |r: &Round| nearest_on_ring(&r.rings[0], here).1.dist(here);
        let k = (0..left.len()).min_by(|&a, &b| near(left[a]).total_cmp(&near(left[b]))).unwrap();
        let root = left.swap_remove(k);
        let (way, leaf) = root.deepest();
        if back {
            root.sew(&mut here, None, gap, &mut rounds);
        } else {
            // Going in, it begins on the edge nearest where it ends: each
            // ring then begins and ends beside the one before, a row out.
            let r = &leaf.rings[0];
            let mid = r.iter().fold(P::new(0.0, 0.0), |a, p| P::new(a.x + p.x, a.y + p.y));
            let mid = P::new(mid.x / r.len() as f64, mid.y / r.len() as f64);
            if rounds.is_empty() {
                here = nearest_on_ring(&root.rings[0], mid).1;
            }
            root.sew(&mut here, Some(&way), gap, &mut rounds);
        }
    }
    if from_center {
        rounds.reverse();
        for r in &mut rounds {
            r.reverse();
        }
    }
    let Some(start) = rounds.first().map(|r| r[0]) else {
        return Vec::new();
    };
    let router = Router::new(rings, rule, gap).through(&depth);
    let mut out = Lines::new(&router);
    for r in &rounds {
        out.sew(r);
    }
    if back {
        out.go(start);
    }
    let mut lines = out.done();
    if back && from_center {
        // Reversing a round trip still starts at the edge. Keep its path
        // intact and move the join to the deepest point on each loop.
        for line in &mut lines {
            let (first, last) = (line[0], *line.last().unwrap());
            if first.dist(last) > 1e-6 {
                // Separate islands cannot return to the first island.
                let Some(close) = router.way(last, first) else { continue };
                line.extend(close);
            }
            line.pop();
            let level = |p| depth.cell(p).map_or(0.0, |k| depth.u[k]);
            let k = (0..line.len()).max_by(|&a, &b| level(line[a]).total_cmp(&level(line[b]))).unwrap();
            line.rotate_left(k);
            line.push(line[0]);
        }
    }
    lines
}

/// `line` without its last `len` (all of it if it's not much longer).
fn short_of_end(line: &[P], len: f64) -> Polyline {
    let total: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
    if total < len * 3.0 {
        return line.to_vec();
    }
    let keep = total - len;
    let mut out = vec![line[0]];
    let mut s = 0.0;
    for w in line.windows(2) {
        let l = w[0].dist(w[1]);
        if s + l >= keep {
            out.push(w[0].lerp(w[1], ((keep - s) / l.max(1e-12)).clamp(0.0, 1.0)));
            break;
        }
        out.push(w[1]);
        s += l;
    }
    out
}

/// Where the row at height `y` is inside `rings`: its spans, left to right.
fn spans(rings: &[Polyline], rule: FillRule, y: f64) -> Vec<(f64, f64)> {
    let mut xs: Vec<(f64, i32)> = Vec::new();
    for r in rings {
        let n = r.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let (a, b) = (r[i], r[(i + 1) % n]);
            let (lo, hi, dir) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
            if lo.y <= y && y < hi.y {
                let t = (y - lo.y) / (hi.y - lo.y);
                xs.push((lo.x + (hi.x - lo.x) * t, dir));
            }
        }
    }
    xs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let (mut w, mut from) = (0, 0.0);
    for (x, d) in xs {
        let was = rule.inside(w);
        w += d;
        let now = rule.inside(w);
        if !was && now {
            from = x;
        } else if was && !now && x > from {
            out.push((from, x));
        }
    }
    out
}

/// The shortest zigzag row laid, in gaps (between its ends, each half a
/// gap inside the edge).
const LEAST_ROW: f64 = 0.25;

/// Zigzag rows from `corner`, and how long the rows are in all.
fn zigzag_lines(rings: &[Polyline], rule: FillRule, gap: f64, corner: Start, back: bool, angle: f64) -> (Vec<Polyline>, f64) {
    // Turned so the rows are level, and mirrored so they start top left.
    let (c, s) = ((-angle).cos(), (-angle).sin());
    let (fx, fy) = match corner {
        Start::TopRight => (-1.0, 1.0),
        Start::BottomLeft => (1.0, -1.0),
        Start::BottomRight => (-1.0, -1.0),
        _ => (1.0, 1.0),
    };
    let to = |p: P| {
        let q = p.rotate(c, s);
        P::new(q.x * fx, q.y * fy)
    };
    let from = |q: P| P::new(q.x * fx, q.y * fy).rotate(c, -s);
    let local: Vec<Polyline> = rings.iter().map(|r| r.iter().map(|&p| to(p)).collect()).collect();
    let (mut ymin, mut ymax) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in local.iter().flatten() {
        ymin = ymin.min(p.y);
        ymax = ymax.max(p.y);
    }
    if !(ymax - ymin > 1e-6) {
        return (Vec::new(), 0.0);
    }
    // Rows no more than a gap apart, spread evenly across; an even number
    // of them to come back to the side it started.
    let mut n = ((ymax - ymin) / gap).ceil().max(1.0) as usize;
    if back && n % 2 == 1 {
        n += 1;
    }
    let step = (ymax - ymin) / n as f64;
    let inset = gap * 0.5;
    // Keep the same row grid across islands, but never search for a way
    // through the unfilled space between them. A hole belongs to its island.
    let islands = if local.len() > 1 {
        boolean::parts(&local, rule)
    } else {
        vec![local]
    };
    #[derive(Clone, Copy)]
    struct Span {
        left: f64,
        right: f64,
        island: usize,
    }
    let rows: Vec<(f64, Vec<Span>)> = (0..n)
        .map(|i| {
            let y = ymin + step * (i as f64 + 0.5);
            let mut row = Vec::new();
            for (island, part) in islands.iter().enumerate() {
                for (a, b) in spans(part, rule, y) {
                    let (left, right) = (a + inset, b - inset);
                    if right - left >= gap * LEAST_ROW {
                        row.push(Span { left, right, island });
                    }
                }
            }
            if islands.len() > 1 {
                row.sort_by(|a, b| a.left.total_cmp(&b.left));
            }
            (y, row)
        })
        .collect();
    // The shape cut into parts where its rows part or meet (a letter M:
    // its legs, the two sides of its V, where they join), each a run of
    // rows one under the other.
    let mut cells: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (r, (_, sp)) in rows.iter().enumerate() {
        let over = |a: Span, b: Span| a.island == b.island && a.left < b.right && b.left < a.right;
        let prev = |c: usize| {
            let (pr, pk) = *cells[c].last().unwrap();
            rows[pr].1[pk]
        };
        let joins: Vec<Option<usize>> = (0..sp.len())
            .map(|j| {
                let from: Vec<usize> = open.iter().copied().filter(|&c| over(prev(c), sp[j])).collect();
                (from.len() == 1 && sp.iter().filter(|&&q| over(prev(from[0]), q)).count() == 1)
                    .then(|| from[0])
            })
            .collect();
        let mut now = Vec::new();
        for (j, join) in joins.into_iter().enumerate() {
            if let Some(c) = join {
                cells[c].push((r, j));
                now.push(c);
                continue;
            }
            {
                cells.push(vec![(r, j)]);
                now.push(cells.len() - 1);
            }
        }
        open = now;
    }
    if cells.is_empty() {
        return (Vec::new(), 0.0);
    }
    let rows_len: f64 = rows.iter().flat_map(|(_, sp)| sp.iter().map(|s| s.right - s.left)).sum();
    // (The ways between rows are looked for inside the outlines less their
    // finest detail, far finer than the yarn: every pair of row ends is
    // held against every segment, and a traced outline has thousands.)
    let coarse: Vec<Vec<Polyline>> =
        islands.iter().map(|part| boolean::simplify_rings(part, gap * 0.03)).collect();
    let routers: Vec<_> = coarse.iter().map(|part| Router::new(part, rule, gap)).collect();
    let ends = |(r, k): (usize, usize)| {
        let (y, sp) = (rows[r].0, rows[r].1[k]);
        (P::new(sp.left, y), P::new(sp.right, y))
    };
    // A part sewn from one corner of it (`top`, `left`): its rows one
    // after the other (out and back, every other one first), each from
    // the end nearer where the one before ended.
    let rows_of = |ci: usize, top: bool, left: bool| -> Vec<(P, P)> {
        let mut seq = cells[ci].clone();
        if !top {
            seq.reverse();
        }
        if back {
            seq = out_and_back(&seq);
        }
        let mut here: Option<P> = None;
        seq.into_iter()
            .map(|rk| {
                let (l, r) = ends(rk);
                let first = match here {
                    None if left => l,
                    None => r,
                    Some(h) if h.dist(l) <= h.dist(r) => l,
                    Some(_) => r,
                };
                let row = if first == l { (l, r) } else { (r, l) };
                here = Some(row.1);
                row
            })
            .collect()
    };
    // Each part from each of its corners: where it's started and where it
    // ends.
    const CORNERS: [(bool, bool); 4] = [(true, true), (true, false), (false, true), (false, false)];
    let ways: Vec<[(P, P); 4]> = (0..cells.len())
        .map(|ci| {
            CORNERS.map(|(top, left)| {
                let rs = rows_of(ci, top, left);
                (rs[0].0, rs[rs.len() - 1].1)
            })
        })
        .collect();
    // The order the parts are sewn in, and from which corner each: the
    // one that has the yarn go least far between them (as the machine
    // couches a letter M in one go: up one leg, down into the V, up out
    // of it and down the other leg), worked out over every order where
    // there are few enough parts, else the nearest each time.
    let n = cells.len();
    let (end_of, start_of) = (|i: usize| ways[i / 4][i % 4].1, |j: usize| ways[j / 4][j % 4].0);
    let island = |i: usize| {
        let (r, k) = cells[i / 4][0];
        rows[r].1[k].island
    };
    let far = |i: usize, j: usize| {
        let (a, b) = (end_of(i), start_of(j));
        if island(i) == island(j)
            && let Some(cost) = routers[island(i)].cost(a, b)
        {
            return cost;
        }
        1e9 + a.dist(b)
    };
    let home = |i: usize| if back { far(i, 0) } else { 0.0 };
    let mut plan: Vec<usize> = Vec::new();
    if n <= 12 {
        let mut cost = vec![vec![0.0; n * 4]; n * 4];
        for i in 0..n * 4 {
            for j in 0..n * 4 {
                if i / 4 != j / 4 {
                    cost[i][j] = far(i, j);
                }
            }
        }
        let full = (1usize << n) - 1;
        let mut best = vec![vec![f64::INFINITY; n * 4]; 1 << n];
        let mut prev = vec![vec![usize::MAX; n * 4]; 1 << n];
        best[1][0] = 0.0;
        for mask in 1..=full {
            if mask & 1 == 0 {
                continue;
            }
            for i in 0..n * 4 {
                let c = best[mask][i];
                if !c.is_finite() || mask & (1 << (i / 4)) == 0 {
                    continue;
                }
                for j in 0..n * 4 {
                    let bit = 1 << (j / 4);
                    if mask & bit != 0 {
                        continue;
                    }
                    let d = c + cost[i][j];
                    if d < best[mask | bit][j] {
                        best[mask | bit][j] = d;
                        prev[mask | bit][j] = i;
                    }
                }
            }
        }
        let mut last = (0..n * 4)
            .filter(|&i| best[full][i].is_finite())
            .min_by(|&a, &b| (best[full][a] + home(a)).total_cmp(&(best[full][b] + home(b))))
            .unwrap_or(0);
        let mut mask = full;
        loop {
            plan.push(last);
            let p = prev[mask][last];
            if p == usize::MAX {
                break;
            }
            mask &= !(1 << (last / 4));
            last = p;
        }
        plan.reverse();
    } else {
        let mut done = vec![false; n];
        let mut at = 0;
        loop {
            plan.push(at);
            done[at / 4] = true;
            // The nearest by the way there: in order of the straight line
            // to each, which no way is shorter than, until that alone is
            // further than the best one found. (The ways are slow to find,
            // and there's one between every two parts.)
            let here = end_of(at);
            // A jump to another island costs the stop plus the straight
            // distance. Only the nearest such jump can win.
            let mut jump: Option<(f64, usize)> = None;
            let mut next = Vec::new();
            for j in (0..n * 4).filter(|j| !done[j / 4]) {
                let d = here.dist(start_of(j));
                if island(at) == island(j) {
                    next.push((d, j));
                } else if jump.is_none_or(|(best, _)| d < best) {
                    jump = Some((d, j));
                }
            }
            next.extend(jump);
            next.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut best: Option<(f64, usize)> = None;
            for (straight, j) in next {
                if best.is_some_and(|b| straight >= b.0) {
                    break;
                }
                let c = far(at, j);
                if best.is_none_or(|b| c < b.0) {
                    best = Some((c, j));
                }
            }
            let Some((_, next)) = best else {
                break;
            };
            at = next;
        }
    }
    let mut lines = Vec::new();
    for group in plan.chunk_by(|&a, &b| island(a) == island(b)) {
        let mut out = Lines::new(&routers[island(group[0])]);
        for &i in group {
            let (top, left) = CORNERS[i % 4];
            for (a, b) in rows_of(i / 4, top, left) {
                out.sew(&[a, b]);
            }
        }
        if back {
            out.go(start_of(group[0]));
        }
        lines.extend(out.done());
    }
    let lines = lines
        .into_iter()
        .map(|l| l.into_iter().map(from).collect())
        .collect();
    (lines, rows_len)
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
        // From each base's second corner to the point, then straight on
        // to the next base's first corner: nothing between.
        let off2 = |p: &P| (p.len() - 200.0).abs() > 8.0;
        for i in 2..pts.len() - 2 {
            if off2(&pts[i - 2]) && off2(&pts[i - 1]) && !off2(&pts[i]) && off2(&pts[i + 2]) {
                assert!(!off2(&pts[i + 1]));
            }
        }
        // About one triangle per 3 mm of its 125.7 mm.
        // (A base: both its ends off the ring.)
        let off = |p: &P| (p.len() - 200.0).abs() > 8.0;
        let bases = pts.windows(2).filter(|w| off(&w[0]) && off(&w[1])).count();
        assert!((40..=42).contains(&bases), "{bases}");
    }

    #[test]
    fn no_stitch_is_longer_than_a_lead_or_a_pitch() {
        let pts = couching(&straight(1000.0), false, 60.0, 18.0);
        assert!(pts.windows(2).all(|w| w[0].dist(w[1]) <= 60.0 + 1e-6));
        // The runs at the ends are kept to leads.
        let first_base = pts.iter().position(|p| p.y.abs() > 1.0).unwrap();
        assert!(pts[..first_base].windows(2).all(|w| w[0].dist(w[1]) <= LEAD_LEN + 1e-6));
    }

    #[test]
    fn from_point_to_point_in_one_stitch() {
        // As Brother sews it: from a triangle's point straight to the
        // next one's, not down to where its base crosses the line first.
        let pts = couching(&straight(300.0), false, 30.0, 18.0);
        let corner = |p: &P| p.y.abs() > 1.0;
        let mut steps = 0;
        for i in 1..pts.len() - 2 {
            // A triangle's point (just after its base), and another
            // triangle's base after the next stitch...
            if !corner(&pts[i]) && corner(&pts[i - 1]) && corner(&pts[i + 2]) {
                // ...so that stitch went straight to the next point.
                assert!(!corner(&pts[i + 1]));
                assert!((pts[i + 1].x - pts[i].x - 30.0).abs() < 1e-6, "{:?}", &pts[i..i + 3]);
                steps += 1;
            }
        }
        assert_eq!(steps, 9);
        // And no needle point on the line where a base crosses it.
        let bases: Vec<f64> = pts.iter().filter(|p| corner(p)).map(|p| p.x).collect();
        assert!(pts.iter().filter(|p| !corner(p)).all(|p| bases.iter().all(|&x| (p.x - x).abs() > 1e-6)));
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

    fn square() -> Polyline {
        vec![
            P::new(0.0, 0.0),
            P::new(200.0, 0.0),
            P::new(200.0, 200.0),
            P::new(0.0, 200.0),
        ]
    }

    fn order(sequence: Sequence, start: Start, back: bool) -> FillOrder {
        FillOrder { sequence, start, back, angle: 0.0 }
    }

    #[test]
    fn a_spiral_from_the_center_ends_at_the_edge() {
        let lines = fill_lines_in(&[square()], FillRule::NonZero, 18.0, &order(Sequence::Spiral, Start::Center, false));
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        let mid = P::new(100.0, 100.0);
        assert!(l[0].dist(mid) < 40.0, "starts in the middle: {:?}", l[0]);
        assert!(l.last().unwrap().dist(mid) > 70.0, "ends at the edge");
    }

    #[test]
    fn a_spiral_out_and_back_ends_where_it_started() {
        for start in [Start::Edge, Start::Center] {
            let lines = fill_lines_in(&[square()], FillRule::NonZero, 18.0, &order(Sequence::Spiral, start, true));
            assert_eq!(lines.len(), 1, "{start:?}");
            let l = &lines[0];
            let distance = l[0].dist(P::new(100.0, 100.0));
            match start {
                Start::Center => assert!(distance < 40.0, "starts in the middle: {:?}", l[0]),
                _ => assert!(distance > 70.0, "starts on the edge: {:?}", l[0]),
            }
            assert!(l[0].dist(*l.last().unwrap()) < 1e-6, "{start:?}");
            assert!(l.windows(2).all(|w| w[0].dist(w[1]) < 200.0));
        }
    }

    #[test]
    fn zigzag_rows_go_back_and_forth_from_the_corner() {
        let lines = fill_lines_in(&[square()], FillRule::NonZero, 18.0, &order(Sequence::Zigzag, Start::TopLeft, false));
        assert_eq!(lines.len(), 1, "one line, one stop");
        let l = &lines[0];
        assert!(l[0].x < 20.0 && l[0].y < 20.0, "top left: {:?}", l[0]);
        assert!(l.iter().all(|p| p.x >= 8.9 && p.x <= 191.1 && p.y > 0.0 && p.y < 200.0));
        // Level rows, each the other way to the one before, no more than
        // a gap apart.
        let rows: Vec<&[P]> = l.chunks(2).collect();
        assert!(rows.len() >= 12);
        for w in rows.windows(2) {
            assert!((w[0][0].y - w[0][1].y).abs() < 1e-6);
            assert!((w[1][0].y - w[0][0].y) <= 18.0 + 1e-6);
            assert!((w[1][1].x - w[1][0].x).signum() == -(w[0][1].x - w[0][0].x).signum());
        }
        let l = &fill_lines_in(&[square()], FillRule::NonZero, 18.0, &order(Sequence::Zigzag, Start::BottomRight, false))[0];
        assert!(l[0].x > 180.0 && l[0].y > 180.0, "bottom right: {:?}", l[0]);
    }

    #[test]
    fn zigzag_out_and_back_ends_where_it_started() {
        for start in [Start::TopLeft, Start::TopRight, Start::BottomLeft, Start::BottomRight] {
            let lines = fill_lines_in(&[square()], FillRule::NonZero, 18.0, &order(Sequence::Zigzag, start, true));
            assert_eq!(lines.len(), 1, "{start:?}");
            let l = &lines[0];
            assert!(l[0].dist(*l.last().unwrap()) < 1e-6, "{start:?}");
            assert!(l.windows(2).all(|w| w[0].dist(w[1]) < 200.0 || (w[0].y - w[1].y).abs() < 1e-6));
        }
    }

    #[test]
    fn zigzag_rows_follow_the_angle() {
        let mut o = order(Sequence::Zigzag, Start::TopLeft, false);
        o.angle = 90f64.to_radians();
        let l = &fill_lines_in(&[square()], FillRule::NonZero, 18.0, &o)[0];
        // Rows up and down.
        assert!((l[0].x - l[1].x).abs() < 1e-6);
        assert!((l[0].y - l[1].y).abs() > 150.0);
    }

    /// A letter M, 60 mm high: two legs and a V between them reaching
    /// most of the way down.
    fn letter_m() -> Polyline {
        [
            (0.0, 600.0), (0.0, 0.0), (150.0, 0.0), (250.0, 300.0), (350.0, 0.0), (500.0, 0.0),
            (500.0, 600.0), (380.0, 600.0), (380.0, 250.0), (290.0, 520.0), (210.0, 520.0),
            (120.0, 250.0), (120.0, 600.0),
        ]
        .iter()
        .map(|&(x, y)| P::new(x, y))
        .collect()
    }

    fn dump(name: &str, lines: &[Polyline]) {
        if let Some(dir) = std::env::var_os("ZIGZAG_COUCHING_DUMP") {
            let text: Vec<String> = lines
                .iter()
                .map(|l| l.iter().map(|p| format!("{:.1},{:.1}", p.x, p.y)).collect::<Vec<_>>().join(" "))
                .collect();
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.txt")), text.join("\n")).unwrap();
        }
    }

    /// A narrower M, as a font's: 39 mm wide, its strokes 8 mm.
    fn font_m() -> Polyline {
        [
            (0.0, 400.0), (0.0, 0.0), (90.0, 0.0), (193.0, 290.0), (296.0, 0.0), (386.0, 0.0),
            (386.0, 400.0), (310.0, 400.0), (310.0, 120.0), (230.0, 400.0), (156.0, 400.0),
            (76.0, 120.0), (76.0, 400.0),
        ]
        .iter()
        .map(|&(x, y)| P::new(x, y))
        .collect()
    }

    /// Zigzag rows laid along a line across the shape follow it round its
    /// bend, as a fill's rows do: round a curved band, they curve with it.
    #[test]
    fn zigzag_rows_follow_a_line_round_a_band() {
        let c = P::new(0.0, 0.0);
        let (r0, r1) = (200.0, 300.0);
        let arc = |r: f64| -> Vec<P> {
            (0..=30).map(|k| {
                let a = std::f64::consts::PI * (k as f64 / 30.0);
                P::new(c.x + r * a.cos(), c.y - r * a.sin())
            }).collect()
        };
        let mut band = arc(r1);
        band.extend(arc(r0).into_iter().rev());
        let line = arc((r0 + r1) / 2.0);
        let order = FillOrder { sequence: Sequence::Zigzag, ..Default::default() };
        let lines = fill_lines_along(std::slice::from_ref(&band), FillRule::NonZero, 18.0, &order, &line);
        assert_eq!(lines.len(), 1, "one line");
        let pts: Vec<P> = lines.iter().flatten().copied().collect();
        assert!(pts.iter().all(|q| { let d = q.dist(c); d > r0 - 2.0 && d < r1 + 2.0 }), "inside the band");
        // Rows round the band: most of the yarn runs the band's way, square
        // to the middle.
        let (mut round, mut total) = (0.0, 0.0);
        for w in pts.windows(2) {
            let d = w[1] - w[0];
            let l = d.len();
            let m = w[0].lerp(w[1], 0.5) - c;
            let radial = (d.dot(m) / (l * m.len()).max(1e-9)).abs();
            total += l;
            if radial < 0.3 {
                round += l;
            }
        }
        assert!(round > 0.85 * total, "{round} of {total} round the band");
    }

    #[test]
    fn a_letter_m_is_couched_in_one_go() {
        for (shape, m) in [("m", letter_m()), ("font-m", font_m())] {
        for (name, o) in [
            ("zigzag", order(Sequence::Zigzag, Start::BottomLeft, false)),
            ("zigzag-auto", order(Sequence::Zigzag, Start::Auto, false)),
            ("zigzag-back", order(Sequence::Zigzag, Start::BottomLeft, true)),
            ("spiral", order(Sequence::Spiral, Start::Edge, false)),
            ("spiral-center", order(Sequence::Spiral, Start::Center, false)),
            ("spiral-back", order(Sequence::Spiral, Start::Edge, true)),
            ("spiral-center-back", order(Sequence::Spiral, Start::Center, true)),
        ] {
            let lines = fill_lines_in(&[m.clone()], FillRule::NonZero, 18.0, &o);
            dump(&format!("{shape}-{name}"), &lines);
            assert_eq!(lines.len(), 1, "{name}: one line, no stops");
            for w in lines[0].windows(2) {
                assert!(
                    segment_inside(&[m.clone()], FillRule::NonZero, w[0], w[1], 4.5),
                    "{name}: the yarn stays inside: {:?}",
                    w
                );
            }
            if o.back {
                assert!(lines[0][0].dist(*lines[0].last().unwrap()) < 1e-6, "{name}");
            }
        }
        }
    }

    /// The same shape is filled the same way each time it's planned.
    #[test]
    fn a_spiral_is_the_same_every_time() {
        let m = letter_m();
        let first = fill_lines_in(std::slice::from_ref(&m), FillRule::NonZero, 18.0, &order(Sequence::Spiral, Start::Edge, false));
        for _ in 0..8 {
            let again = fill_lines_in(std::slice::from_ref(&m), FillRule::NonZero, 18.0, &order(Sequence::Spiral, Start::Edge, false));
            assert_eq!(first, again);
        }
    }

    #[test]
    fn zigzag_routes_each_island_separately() {
        let rings: Vec<_> = (0..64).map(|k| {
            let p = P::new((k % 8) as f64 * 80.0, (k / 8) as f64 * 80.0);
            square().into_iter().map(|q| p + q * 0.25).collect()
        }).collect();
        let was = std::time::Instant::now();
        for back in [false, true] {
            let lines = fill_lines_in(&rings, FillRule::NonZero, 18.0, &order(Sequence::Zigzag, Start::Auto, back));
            assert_eq!(lines.len(), rings.len());
            for ring in &rings {
                let inside = |p| crate::geom::point_inside(std::slice::from_ref(ring), FillRule::NonZero, p);
                let line = lines.iter().find(|l| inside(l[0])).unwrap();
                assert!(line.iter().copied().all(inside));
                if back {
                    assert!(line[0].dist(*line.last().unwrap()) < 1e-6);
                }
            }
        }
        assert!(was.elapsed().as_secs_f64() < 5.0, "{:?}", was.elapsed());
    }

    /// A shape with many holes, its rows in dozens of parts, doesn't have
    /// the way between every two of them found.
    #[test]
    fn zigzag_rows_round_many_holes_are_quick() {
        let sq = |x: f64, y: f64, w: f64| vec![P::new(x, y), P::new(x + w, y), P::new(x + w, y + w), P::new(x, y + w)];
        let mut rings = vec![sq(0.0, 0.0, 1000.0)];
        for k in 0..20 {
            rings.push(sq(60.0 + 190.0 * (k % 5) as f64, 80.0 + 230.0 * (k / 5) as f64, 90.0));
        }
        let was = std::time::Instant::now();
        let lines = fill_lines_in(&rings, FillRule::EvenOdd, 18.0, &order(Sequence::Zigzag, Start::Auto, false));
        let took = was.elapsed();
        eprintln!("20 holes: {took:?}, {} lines", lines.len());
        assert!(!lines.is_empty() && took.as_secs_f64() < 5.0, "{took:?}");
    }
}
