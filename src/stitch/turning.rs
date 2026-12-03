//! Rows that turn with a line through a shape.
//!
//! A stroke too wide for a satin's stitches (over
//! [`AUTO_MAX_WIDTH`](super::satin::AUTO_MAX_WIDTH)) isn't filled all one
//! way: it's sewn in rows square to a line through it, its own middle
//! line, each row ending on the shape's outline. Where the line bends the
//! rows fan round with it; into a round end they shorten, and they lie
//! along a flat one. What digitizing software calls a turning fill, or a
//! satin with its long stitches split.
//!
//! The rows are handed on as a satin column's rails (their ends in order,
//! kept in step row for row), so they're underlaid, sewn, joined and shown
//! as any column is; its top stitches are then broken into a fill's (see
//! [`SatinParams::rows`](super::satin::SatinParams::rows)).

use super::cat::Tri;
use super::satin::Rails;
use crate::geom::{P, Polyline, cross};

/// Rows this far apart along the line make the rails, units: close enough
/// that the rails follow the outline between them.
const STEP: f64 = 3.0;
/// A column sewn in rows is at least this many times as long as it's
/// wide: less, and it's a patch, with no way along it for rows to turn
/// with.
const LONG: f64 = 1.5;
/// And its rows cover at least this much of it, and no more than that
/// much beyond it: less, and it isn't one stroke (it forks, or folds back
/// on itself where a row is cut off by the first outline it meets).
const COVERS: f64 = 0.97;
/// And nowhere so bent that the rows' ends on the inside of the bend are
/// less than this far apart for how far apart they are on the outside
/// (over a stretch as long as half its width): tighter, and they all but
/// meet at a point there, a pile of thread however many stop short.
const INSIDE: f64 = 0.25;
/// The middle line is smoothed over points about this much of the
/// stroke's width apart.
const SMOOTH: f64 = 0.2;
/// How much of the stroke's width is cut off each end of the line first
/// found for it (which comes round to wherever the tip was taken to be)
/// and run straight on instead.
const TRIM: f64 = 0.6;

/// A line through a shape: evenly spaced points, run straight on past its
/// ends if it's open.
struct Line {
    pts: Polyline,
    step: f64,
    closed: bool,
}

impl Line {
    /// `pts` (a closed line's last point not repeated) resampled about
    /// `step` apart and smoothed. `None` if it has no length.
    fn smooth(pts: &[P], closed: bool, step: f64) -> Option<Line> {
        let mut src = pts.to_vec();
        if closed {
            src.push(*pts.first()?);
        }
        let total = crate::geom::polyline_length(&src);
        if total < 1e-6 || step <= 0.0 {
            return None;
        }
        let n = ((total / step).round() as usize).max(if closed { 6 } else { 2 });
        let step = total / n as f64;
        // Evenly along it.
        let mut out: Polyline = Vec::with_capacity(n + 1);
        let (mut i, mut walked) = (0usize, 0.0);
        for k in 0..=n {
            let s = k as f64 * step;
            while i + 2 < src.len() && walked + src[i].dist(src[i + 1]) < s {
                walked += src[i].dist(src[i + 1]);
                i += 1;
            }
            let seg = src[i].dist(src[i + 1]);
            let t = if seg > 1e-12 { ((s - walked) / seg).clamp(0.0, 1.0) } else { 0.0 };
            out.push(src[i].lerp(src[i + 1], t));
        }
        if closed {
            out.pop();
        }
        let m = out.len();
        for _ in 0..4 {
            let was = out.clone();
            for k in 0..m {
                let (before, after) = if closed {
                    (was[(k + m - 1) % m], was[(k + 1) % m])
                } else if k == 0 || k + 1 == m {
                    continue;
                } else {
                    (was[k - 1], was[k + 1])
                };
                out[k] = (before + was[k] * 2.0 + after) * 0.25;
            }
        }
        Some(Line { pts: out, step, closed })
    }

    fn len(&self) -> f64 {
        let n = if self.closed { self.pts.len() } else { self.pts.len() - 1 };
        n as f64 * self.step
    }

    /// The point `s` along it (the points are taken as `step` apart: they
    /// were, before they were smoothed). Round and round a closed line;
    /// straight on past an open one's ends.
    fn at(&self, s: f64) -> P {
        let m = self.pts.len();
        let u = s / self.step;
        if self.closed {
            let u = u.rem_euclid(m as f64);
            let i = (u.floor() as usize).min(m - 1);
            return self.pts[i].lerp(self.pts[(i + 1) % m], u - i as f64);
        }
        let i = (u.floor().max(0.0) as usize).min(m - 2);
        self.pts[i].lerp(self.pts[i + 1], u - i as f64)
    }

    /// The way it runs at `s`.
    fn tangent(&self, s: f64) -> P {
        (self.at(s + self.step) - self.at(s - self.step)).norm()
    }
}

/// The row square to `line` at `s`: the stretch of it inside the shape
/// that the line's own point there lies on, from its left to its right.
/// `None` where the line is outside the shape.
fn row(rings: &[Polyline], line: &Line, s: f64) -> Option<(P, P)> {
    let (p, n) = (line.at(s), line.tangent(s).perp());
    // Where the row's line crosses the outline: each edge whose ends are
    // on opposite sides of it (an end on it counts as one side, so a
    // corner it passes through is crossed once).
    let mut ts: Vec<f64> = Vec::new();
    for ring in rings {
        let m = ring.len();
        for i in 0..m {
            let (u, v) = (ring[i], ring[(i + 1) % m]);
            let (su, sv) = (cross(n, u - p), cross(n, v - p));
            if (su >= 0.0) != (sv >= 0.0) {
                let w = su / (su - sv);
                ts.push((u.lerp(v, w) - p).dot(n));
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.chunks_exact(2)
        .find(|c| c[0] <= 0.0 && 0.0 <= c[1])
        .map(|c| (p + n * c[0], p + n * c[1]))
}

/// The rows square to `line` across the shape, [`STEP`] apart: all the
/// way round a closed line; along an open one from its middle out to
/// where it leaves the shape each way, the last row each way right at the
/// shape's end, and none more than `beyond` past the line's own ends (run
/// on far enough, a line that was curling comes back into the shape).
/// `None` if a closed line leaves the shape, or an open one's middle is
/// outside it.
fn rows(rings: &[Polyline], line: &Line, beyond: f64) -> Option<Vec<(P, P)>> {
    let len = line.len();
    if line.closed {
        let n = (len / STEP).ceil().max(8.0) as usize;
        return (0..n).map(|k| row(rings, line, k as f64 * len / n as f64)).collect();
    }
    let mid = len * 0.5;
    let mut out = vec![row(rings, line, mid)?];
    let reach = mid + beyond;
    for way in [-1.0, 1.0] {
        let mut s = mid;
        loop {
            let next = s + way * STEP;
            match row(rings, line, next) {
                Some(r) if (next - mid).abs() < reach => {
                    out.push(r);
                    s = next;
                }
                _ => {
                    // The shape's end is between the two: the last row
                    // that's in it.
                    let (mut inside, mut outside) = (s, next);
                    let mut last = None;
                    for _ in 0..14 {
                        let at = (inside + outside) * 0.5;
                        match row(rings, line, at) {
                            Some(r) => (inside, last) = (at, Some(r)),
                            None => outside = at,
                        }
                    }
                    out.extend(last);
                    break;
                }
            }
        }
        if way < 0.0 {
            out.reverse();
        }
    }
    Some(out)
}

/// A column whose stitches are `rows`, in order.
fn rails_of(rows: &[(P, P)], closed: bool) -> Rails {
    let mut a: Polyline = rows.iter().map(|r| r.0).collect();
    let mut b: Polyline = rows.iter().map(|r| r.1).collect();
    if closed {
        a.push(a[0]);
        b.push(b[0]);
    }
    let mut sync = Vec::with_capacity(rows.len());
    let (mut sa, mut sb) = (0.0, 0.0);
    for k in 1..rows.len() {
        sa += a[k - 1].dist(a[k]);
        sb += b[k - 1].dist(b[k]);
        sync.push((sa, sb));
    }
    Rails { a, b, closed, sync }
}

/// The area a ring encloses.
fn area(ring: &[P]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| cross(ring[i], ring[(i + 1) % n])).sum::<f64>().abs() * 0.5
}

/// Whether any row crosses the next.
fn crossed(rows: &[(P, P)], closed: bool) -> bool {
    let n = rows.len();
    let pairs = if closed { n } else { n.saturating_sub(1) };
    (0..pairs).any(|k| {
        let ((p, q), (r, s)) = (rows[k], rows[(k + 1) % n]);
        let (d, e) = (q - p, s - r);
        let den = cross(d, e);
        if den.abs() < 1e-12 {
            return false;
        }
        let (t, u) = (cross(r - p, e) / den, cross(r - p, d) / den);
        // (Two that meet at their very ends, at a tip, haven't crossed.)
        t > 1e-6 && t < 1.0 - 1e-6 && u > 1e-6 && u < 1.0 - 1e-6
    })
}

/// A part's middle line by its chordal axis (see [`super::cat`]): the
/// middles of the chords across it, from one end of the longest way
/// through it to the other (a stroke's length: what forks off it, into
/// the corners of an end, is shorter), or round its hole. And whether
/// it's a closed line, and how wide the part usually is across it.
/// `None` for a part with more than one hole, or none to triangulate.
fn axis(comp: &[Polyline]) -> Option<(Polyline, bool, f64)> {
    if comp.len() > 2 {
        return None;
    }
    let (s, tris) = super::cat::triangles(comp);
    let n = tris.len();
    if n < 3 {
        return None;
    }
    let chord = |t: usize, j: usize| (s.pts[tris[t].v[(j + 1) % 3]], s.pts[tris[t].v[(j + 2) % 3]]);
    let centre = |t: usize| (s.pts[tris[t].v[0]] + s.pts[tris[t].v[1]] + s.pts[tris[t].v[2]]) * (1.0 / 3.0);
    let across = |t: usize, to: usize| (0..3).find(|&j| tris[t].next[j] == Some(to));
    let median = |mut widths: Vec<f64>| {
        widths.sort_by(f64::total_cmp);
        widths.get(widths.len() / 2).copied()
    };
    if comp.len() == 2 {
        // Round the hole: what's left when every triangle with one way
        // on is taken off, again and again.
        let mut links: Vec<usize> = tris.iter().map(Tri::chords).collect();
        let mut gone = vec![false; n];
        let mut ends: Vec<usize> = (0..n).filter(|&t| links[t] <= 1).collect();
        while let Some(t) = ends.pop() {
            gone[t] = true;
            for o in tris[t].next.iter().flatten().copied() {
                if !gone[o] {
                    links[o] -= 1;
                    if links[o] == 1 {
                        ends.push(o);
                    }
                }
            }
        }
        let start = (0..n).find(|&t| !gone[t])?;
        let (mut line, mut widths) = (Vec::new(), Vec::new());
        let (mut prev, mut here) = (usize::MAX, start);
        loop {
            let j = (0..3).find(|&j| tris[here].next[j].is_some_and(|o| !gone[o] && o != prev))?;
            let (a, b) = chord(here, j);
            line.push(a.lerp(b, 0.5));
            widths.push(a.dist(b));
            (prev, here) = (here, tris[here].next[j]?);
            if here == start {
                break;
            }
            if line.len() > n {
                return None;
            }
        }
        return Some((line, true, median(widths)?));
    }
    // The furthest triangle from `from`, by way of the triangles between
    // (their middles), and how each was come to.
    let furthest = |from: usize| -> (usize, Vec<usize>) {
        let mut came = vec![usize::MAX; n];
        let mut far = vec![-1.0f64; n];
        far[from] = 0.0;
        let mut todo = vec![from];
        let mut best = from;
        while let Some(t) = todo.pop() {
            for o in tris[t].next.iter().flatten().copied() {
                if far[o] < 0.0 {
                    far[o] = far[t] + centre(t).dist(centre(o));
                    came[o] = t;
                    if far[o] > far[best] {
                        best = o;
                    }
                    todo.push(o);
                }
            }
        }
        (best, came)
    };
    let (one, _) = furthest(0);
    let (other, came) = furthest(one);
    let mut way = vec![other];
    while *way.last()? != one {
        way.push(*came.get(*way.last()?).filter(|&&c| c != usize::MAX)?);
    }
    if way.len() < 3 {
        return None;
    }
    // From the corner of the first triangle that's off its chord, by the
    // middle of each chord crossed, to the last one's.
    let tip = |t: usize, j: usize| s.pts[tris[t].v[j]];
    let mut line = vec![tip(way[0], across(way[0], way[1])?)];
    let mut widths = Vec::new();
    for w in way.windows(2) {
        let (a, b) = chord(w[0], across(w[0], w[1])?);
        line.push(a.lerp(b, 0.5));
        widths.push(a.dist(b));
    }
    let last = way.len() - 1;
    line.push(tip(way[last], across(way[last], way[last - 1])?));
    Some((line, false, median(widths)?))
}

/// An open line with `trim` cut off each end and run on from there as it
/// was bending: in the arc it made over the stretch before, twice `trim`
/// long, for as far as was cut off. (Not straight on: round a bend, rows square
/// to that would meet a flat end at a slant.) Left as it is if it's too
/// short to cut.
fn run_on(line: &[P], trim: f64, step: f64) -> Polyline {
    let total = crate::geom::polyline_length(line);
    if total < 3.0 * trim || line.len() < 3 || step <= 0.0 {
        return line.to_vec();
    }
    // Evenly, `step` apart or less, between the cuts.
    let n = (((total - 2.0 * trim) / step).ceil() as usize).max(2);
    let each = (total - 2.0 * trim) / n as f64;
    let mut kept: Polyline = Vec::with_capacity(n + 1);
    let (mut i, mut walked) = (0usize, 0.0);
    for k in 0..=n {
        let at = trim + k as f64 * each;
        while i + 2 < line.len() && walked + line[i].dist(line[i + 1]) < at {
            walked += line[i].dist(line[i + 1]);
            i += 1;
        }
        let seg = line[i].dist(line[i + 1]);
        let t = if seg > 1e-12 { ((at - walked) / seg).clamp(0.0, 1.0) } else { 0.0 };
        kept.push(line[i].lerp(line[i + 1], t));
    }
    // The arc an end makes over its last stretch (the circle that fits
    // its points best: steadier than how the very last of them turn), no
    // tighter than a stroke that wide can bend; and on round it.
    let over = ((2.0 * trim / each).ceil() as usize).clamp(3, n + 1);
    let more = (trim / each).ceil() as usize;
    let tightest = 1.5 * trim;
    let onward = |pts: &[P]| -> Polyline {
        let m = pts.len();
        let end = &pts[m - over..];
        let mid = end.iter().fold(P::new(0.0, 0.0), |a, &q| a + q) * (1.0 / over as f64);
        // (x² + y² + Dx + Ey + F = 0, by least squares, about their middle.)
        let (mut sxx, mut sxy, mut syy, mut sxz, mut syz, mut sz) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for &q in end {
            let (x, y) = (q.x - mid.x, q.y - mid.y);
            let z = x * x + y * y;
            sxx += x * x;
            sxy += x * y;
            syy += y * y;
            sxz += x * z;
            syz += y * z;
            sz += z;
        }
        let det = sxx * syy - sxy * sxy;
        let mut d = (pts[m - 1] - pts[m - 2]).norm();
        let mut turn = 0.0;
        if det.abs() > 1e-9 * (sxx + syy).powi(2).max(1e-12) {
            let cx = 0.5 * (sxz * syy - syz * sxy) / det;
            let cy = 0.5 * (syz * sxx - sxz * sxy) / det;
            let radius = (cx * cx + cy * cy + sz / over as f64).sqrt();
            let to_centre = (mid + P::new(cx, cy)) - pts[m - 1];
            if radius < 50.0 * trim && to_centre.len() > 1e-6 {
                // Along the circle, the way the line was going.
                let along = to_centre.norm().perp();
                let along = if along.dot(d) < 0.0 { -along } else { along };
                turn = cross(along, to_centre).signum() * each / radius.max(tightest);
                d = along;
            }
        }
        let mut at = pts[m - 1];
        (0..more)
            .map(|_| {
                d = d.rotate(turn.cos(), turn.sin());
                at = at + d * each;
                at
            })
            .collect()
    };
    let after = onward(&kept);
    kept.reverse();
    let mut before = onward(&kept);
    kept.reverse();
    before.reverse();
    before.extend(kept);
    before.extend(after);
    before
}

/// A row's middle is this far from the line it's square to, at most, as
/// a share of the row, where the line is in the middle of the shape.
const OFF: f64 = 0.12;
/// And no more than this share of a line is cut from an end for not
/// being.
const OFF_MOST: f64 = 0.4;
/// A line down a shape is its middle line if it's in the middle of the
/// row across it for this much of its length (not at an end cut at a
/// slant, the very tip of a round one, or where a traced outline
/// wanders).
const MIDDLE: f64 = 0.55;
/// A shape's outline has hollows a row could be cut short by when this
/// much of what a band stretched round it would hold is outside it.
const HOLLOW: f64 = 0.1;
/// The rows across a stroke's middle line cover it once: this many times
/// its area at most (round a bend the inner ends of them overlap).
const PILED: f64 = 1.5;
/// And this much of it at least: less, and the line is one arm's of a
/// shape that forks.
const COVERED: f64 = 0.5;
/// And in the middle of a row means within this of it, units, however
/// narrow the row: a sliver's line is no nearer its middle than it was
/// traced.
const NEAR: f64 = 1.5;

/// An open shape's chordal axis without what of each end isn't in the
/// middle of the shape: at a flat end it runs off to one of the corners,
/// from as far back as the end is wide, and the arc that end is run on
/// in (see [`run_on`]) would be fitted to that. From the middle of it out
/// each way, as far as the rows square to it have their own middles on
/// it. Left as it is if it isn't in the middle even there.
fn centred(comp: &[Polyline], middle: &[P], step: f64) -> Polyline {
    let Some(line) = Line::smooth(middle, false, step) else {
        return middle.to_vec();
    };
    let on = |s: f64| {
        row(comp, &line, s).is_some_and(|(a, b)| {
            line.at(s).dist(a.lerp(b, 0.5)) <= OFF * a.dist(b)
        })
    };
    let len = line.len();
    if !on(0.5 * len) {
        return middle.to_vec();
    }
    let (mut from, mut to) = (0.5 * len, 0.5 * len);
    while from > 0.0 && on(from - STEP) {
        from -= STEP;
    }
    while to < len && on(to + STEP) {
        to += STEP;
    }
    // (An end that's in the middle all the way is kept whole: a round
    // one's, a pointed one's.)
    let from = if from <= STEP { 0.0 } else { from.min(OFF_MOST * len) };
    let to = if to >= len - STEP { len } else { to.max((1.0 - OFF_MOST) * len) };
    let n = (((to - from) / STEP).ceil() as usize).max(2);
    (0..=n).map(|k| line.at(from + (to - from) * k as f64 / n as f64)).collect()
}

/// The line down the middle of a part of a shape (its outline, then its
/// hole if it has one), from one end of the longest way through it to the
/// other: the line a fill's rows follow when the fill is told to follow
/// its shape. `None` for a part with no ends (a ring, round its hole) or
/// more than one hole, or one a line doesn't run down the middle of (see
/// `down_the_middle`): a square, a blot, a star.
pub fn middle_line(comp: &[Polyline]) -> Option<Polyline> {
    let (middle, closed, width) = axis(comp)?;
    if closed {
        return None;
    }
    let step = (SMOOTH * width).max(2.0 * STEP);
    // What of it is in the middle of the shape (not its ends: a flat
    // one's runs off to a corner), smoothed.
    // (And not the last of each end even so, as far back as the shape is
    // wide: it's found again from the rows there, below.)
    let core = centred(comp, &middle, step);
    let (total, trim) = (crate::geom::polyline_length(&core), TRIM * width);
    let core = if total > 3.0 * trim {
        let n = (((total - 2.0 * trim) / STEP).ceil() as usize).max(2);
        let each = (total - 2.0 * trim) / n as f64;
        let mut kept: Polyline = Vec::with_capacity(n + 1);
        let (mut i, mut walked) = (0usize, 0.0);
        for k in 0..=n {
            let at = trim + k as f64 * each;
            while i + 2 < core.len() && walked + core[i].dist(core[i + 1]) < at {
                walked += core[i].dist(core[i + 1]);
                i += 1;
            }
            let seg = core[i].dist(core[i + 1]);
            let t = if seg > 1e-12 { ((at - walked) / seg).clamp(0.0, 1.0) } else { 0.0 };
            kept.push(core[i].lerp(core[i + 1], t));
        }
        kept
    } else {
        core
    };
    let mut line = Line::smooth(&core, false, step)?;
    let across = |p: P, n: P| row_across(comp, p, n);
    // Each point of it to the middle of the row square to it there.
    // (Smoothing draws a line in round a bend, by a good half millimetre
    // on a tight one: rows laid beside it then cross the shape's sides at
    // a slant, and the outermost come out in bits. Twice, for the rows
    // turn a little as the line moves. Where a row isn't one from side to
    // side, the line moves over as far as it did nearest by.)
    for _ in 0..2 {
        let off: Vec<Option<f64>> = (0..line.pts.len())
            .map(|k| {
                let s = k as f64 * line.step;
                let (p, n) = (line.at(s), line.tangent(s).perp());
                let (a, b) = across(p, n)?;
                let by = (a.lerp(b, 0.5) - p).dot(n);
                (by.abs() <= OFF * a.dist(b)).then_some(by)
            })
            .collect();
        let known: Vec<usize> = (0..off.len()).filter(|&k| off[k].is_some()).collect();
        if known.is_empty() {
            break;
        }
        let pts: Polyline = (0..line.pts.len())
            .map(|k| {
                let near = known.iter().min_by_key(|&&j| j.abs_diff(k)).copied().unwrap_or(k);
                let n = line.tangent(k as f64 * line.step).perp();
                line.pts[k] + n * off[near].unwrap_or(0.0)
            })
            .collect();
        line.pts = pts;
    }
    // Then on to each end of the shape, a step at a time: on round the
    // bend it's making, and to the middle of the row there. (Not run on
    // blind: the line a fill follows has to be in the middle all the way,
    // or the rows beside it meet the sides at a slant near the ends.)
    // Where the row isn't one from side to side (an end cut at a slant,
    // a round one's last of all), on round the bend as it is, to where it
    // leaves the shape.
    let onward = |pts: &mut Polyline| {
        let most = pts.len() + (2.0 * crate::geom::polyline_length(pts) / line.step) as usize + 8;
        // (How wide the last row was that the line was put in the middle
        // of: one much narrower or wider than that has met the end.)
        let mut wide = width;
        while pts.len() >= 3 && pts.len() < most {
            let m = pts.len();
            let (u, v) = (pts[m - 2] - pts[m - 3], pts[m - 1] - pts[m - 2]);
            let turn = cross(u, v).atan2(u.dot(v)).clamp(-0.5, 0.5);
            let (sin, cos) = turn.sin_cos();
            let ahead = P::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos).norm();
            // The furthest of a step, a half, a quarter… that's still in
            // the shape: the last is at its very end.
            let mut reach = line.step;
            let mut found = None;
            while reach > 0.05 * line.step {
                let next = pts[m - 1] + ahead * reach;
                if let Some((a, b)) = across(next, ahead.perp()) {
                    let (mid, w) = (a.lerp(b, 0.5), a.dist(b));
                    let whole = reach == line.step
                        && (w - wide).abs() <= 0.2 * wide
                        && mid.dist(next) <= OFF * w;
                    if whole {
                        wide = w;
                    }
                    found = Some(if whole { mid } else { next });
                    break;
                }
                reach *= 0.5;
            }
            match found {
                Some(q) => pts.push(q),
                None => break,
            }
            if reach < line.step {
                break;
            }
        }
    };
    let mut pts = line.pts.clone();
    onward(&mut pts);
    pts.reverse();
    onward(&mut pts);
    pts.reverse();
    // Is it a way through the shape, though? The longest way through a
    // square's triangles runs corner to corner, a blot's from wherever
    // to wherever, and a star's out along two of its arms: lines, and
    // none that rows can follow.
    (crate::geom::polyline_length(&pts) > width && down_the_middle(comp, &pts, width)).then_some(pts)
}

/// The stretch of the line square to `n` through `p` that's inside the
/// shape and has `p` on it, from its left to its right.
fn row_across(comp: &[Polyline], p: P, n: P) -> Option<(P, P)> {
    let mut ts: Vec<f64> = Vec::new();
    for ring in comp {
        let m = ring.len();
        for i in 0..m {
            let (u, v) = (ring[i], ring[(i + 1) % m]);
            let (su, sv) = (cross(n, u - p), cross(n, v - p));
            if (su >= 0.0) != (sv >= 0.0) {
                ts.push((u.lerp(v, su / (su - sv)) - p).dot(n));
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.chunks_exact(2)
        .find(|c| c[0] <= 0.0 && 0.0 <= c[1])
        .map(|c| (p + n * c[0], p + n * c[1]))
}

/// Whether `line` (points evenly along it) runs down the middle of the
/// shape as a stroke's middle line does: in the middle of the row across
/// it for most of its length (see `MIDDLE`), longer than its widest row
/// by what makes a column of a patch (see `LONG`), and its rows covering
/// the shape once, not piled on each other (see `PILED`) as they are
/// across a line that doubles through a shape with no one way along it.
fn down_the_middle(comp: &[Polyline], line: &[P], width: f64) -> bool {
    let m = line.len();
    if m < 3 {
        return false;
    }
    let rows: Vec<Option<(P, P)>> = (1..m - 1)
        .map(|k| {
            let along = line[k + 1] - line[k - 1];
            (along.len() > 1e-9).then(|| row_across(comp, line[k], along.norm().perp())).flatten()
        })
        .collect();
    let centred = rows
        .iter()
        .zip(&line[1..])
        .filter(|(row, p)| row.is_some_and(|(a, b)| a.lerp(b, 0.5).dist(**p) <= (OFF * a.dist(b)).max(NEAR)))
        .count();
    let widest = rows.iter().flatten().map(|(a, b)| a.dist(*b)).fold(width, f64::max);
    let covered: f64 = (1..m - 1)
        .zip(&rows)
        .map(|(k, row)| row.map_or(0.0, |(a, b)| a.dist(b)) * 0.5 * (line[k].dist(line[k - 1]) + line[k].dist(line[k + 1])))
        .sum();
    centred as f64 >= MIDDLE * rows.len() as f64
        && crate::geom::polyline_length(line) >= LONG * widest
        && covered <= PILED * area_of(comp)
        && covered >= COVERED * area_of(comp)
}

/// A part's area: its outline's, less its holes'.
fn area_of(comp: &[Polyline]) -> f64 {
    let ring = |r: &Polyline| {
        let n = r.len();
        (0..n).map(|k| cross(r[k], r[(k + 1) % n])).sum::<f64>().abs() / 2.0
    };
    comp.iter().enumerate().map(|(k, r)| if k == 0 { ring(r) } else { -ring(r) }).sum()
}

/// The line a fill's rows follow when the fill is told to follow its
/// shape (a part of it: its outline, then its hole if it has one). A
/// shape with no hollows in its outline (a rectangle, a disc, an oval, a
/// triangle: see `HOLLOW`) has no side for a straight row to be cut
/// short by, and is sewn straight, the long way across it. One with
/// hollows, round its bends by its middle line, if it has one; and one
/// that has none (a star, a blot) the long way across all the same.
/// `None` for a ring, which has no ends for a line to run between, and a
/// part with more than one hole.
pub fn way_through(comp: &[Polyline]) -> Option<Polyline> {
    let [outline] = comp else {
        return middle_line(comp);
    };
    let straight = long_way(comp).map(|(a, b)| vec![a, b]);
    let band = crate::geom::convex_hull(outline);
    if area_of(comp) >= (1.0 - HOLLOW) * area_of(std::slice::from_ref(&band)) {
        return straight;
    }
    middle_line(comp).or(straight)
}

/// The long way across a part of a shape, straight, from one side of it
/// to the other through its centre: along its principal axis (the line
/// its area lies closest to). Of a shape with none, as far across one
/// way as another (a square, a disc), along the long side of the
/// smallest box round it: of boxes as good as the smallest, the one most
/// nearly upright, and of a box as wide as it's long, the side most
/// nearly level. `None` for a part with no size.
pub fn long_way(comp: &[Polyline]) -> Option<(P, P)> {
    let ring = comp.first()?;
    let n = ring.len();
    // Its area, its centre and its second moments about the centre.
    let (mut a, mut cx, mut cy, mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..n {
        let (p, q) = (ring[k], ring[(k + 1) % n]);
        let c = cross(p, q);
        a += c;
        cx += (p.x + q.x) * c;
        cy += (p.y + q.y) * c;
        xx += (p.x * p.x + p.x * q.x + q.x * q.x) * c;
        yy += (p.y * p.y + p.y * q.y + q.y * q.y) * c;
        xy += (p.x * q.y + 2.0 * p.x * p.y + 2.0 * q.x * q.y + q.x * p.y) * c;
    }
    if a.abs() < 1e-9 {
        return None;
    }
    let (area, mid) = (a / 2.0, P::new(cx / (3.0 * a), cy / (3.0 * a)));
    let (xx, yy, xy) = (
        xx / 12.0 / area - mid.x * mid.x,
        yy / 12.0 / area - mid.y * mid.y,
        xy / 24.0 / area - mid.x * mid.y,
    );
    let spread = (((xx - yy) / 2.0).powi(2) + xy * xy).sqrt();
    let (most, least) = ((xx + yy) / 2.0 + spread, (xx + yy) / 2.0 - spread);
    if !(least > 1e-12) {
        return None;
    }
    let hull = crate::geom::convex_hull(ring);
    // From one side of the shape to the other, through `mid`, along `d`:
    // left to right, or top to bottom.
    let through = |mid: P, d: P| {
        let d = if d.x < -1e-9 || (d.x.abs() <= 1e-9 && d.y < 0.0) { -d } else { d };
        let (lo, hi) = hull
            .iter()
            .map(|q| (*q - mid).dot(d))
            .fold((f64::MAX, f64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
        (mid + d * lo, mid + d * hi)
    };
    // (Further across one way than another by a tenth, at least: less,
    // and a traced disc's unevenness would turn its rows any way.)
    if (most / least).sqrt() > 1.1 {
        let turn = 0.5 * (2.0 * xy).atan2(xx - yy);
        return Some(through(mid, P::new(turn.cos(), turn.sin())));
    }
    // (The smallest box round a shape has a side along one of its
    // hull's; and level is tried with them, for a disc.)
    let m = hull.len();
    let boxed = |u: P| {
        let v = u.perp();
        let (mut lo, mut hi) = (P::new(f64::MAX, f64::MAX), P::new(f64::MIN, f64::MIN));
        for q in &hull {
            let (x, y) = (q.dot(u), q.dot(v));
            lo = P::new(lo.x.min(x), lo.y.min(y));
            hi = P::new(hi.x.max(x), hi.y.max(y));
        }
        (u, hi.x - lo.x, hi.y - lo.y)
    };
    let boxes: Vec<(P, f64, f64)> = (0..m)
        .map(|k| hull[(k + 1) % m] - hull[k])
        .filter(|e| e.len() > 1e-9)
        .map(|e| e.norm())
        .chain([P::new(1.0, 0.0)])
        .map(boxed)
        .collect();
    let smallest = boxes.iter().map(|b| b.1 * b.2).fold(f64::MAX, f64::min);
    let tilt = |d: P| d.x.abs().min(d.y.abs());
    let &(u, long, wide) = boxes
        .iter()
        .filter(|b| b.1 * b.2 <= 1.05 * smallest)
        .min_by(|a, b| tilt(a.0).total_cmp(&tilt(b.0)))?;
    let v = u.perp();
    let by_u = if (long - wide).abs() <= 0.05 * long.max(wide) { u.x.abs() >= v.x.abs() } else { long > wide };
    Some(through(mid, if by_u { u } else { v }))
}

/// A part of a shape (its outline, then its hole if it has one) that's
/// too wide for a satin's stitches as one column of rows that turn with
/// it. `None` if it isn't one stroke, longer than it's wide, that rows
/// square to its middle line cover: a disc, a blot, a shape that forks.
pub fn column(comp: &[Polyline]) -> Option<Rails> {
    // Its middle line: first its chordal axis; then, an open one's ends
    // run on in place of wherever that came out to the outline, between
    // the ends of the rows square to it.
    let (middle, closed, width) = axis(comp)?;
    let step = (SMOOTH * width).max(2.0 * STEP);
    // (An open one's ends: where the rows are cut off by the end itself,
    // their middles aren't the stroke's.)
    let line_of = |middle: &[P]| {
        if closed {
            Line::smooth(middle, true, step)
        } else {
            Line::smooth(&run_on(middle, TRIM * width, step), false, step)
        }
    };
    let middle = if closed { middle } else { centred(comp, &middle, step) };
    let mut line = line_of(&middle)?;
    let mut found = rows(comp, &line, width)?;
    for _ in 0..3 {
        let middle: Polyline = found.iter().map(|(a, b)| a.lerp(*b, 0.5)).collect();
        line = line_of(&middle)?;
        found = rows(comp, &line, width)?;
    }
    let widest = found.iter().map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
    if found.len() < 4 || line.len() < LONG * widest || crossed(&found, closed) {
        return None;
    }
    // How the rows' ends keep up with each other round its bends (not
    // within its width of an open one's ends, where the outline comes
    // round to them).
    let n = found.len();
    let half = ((0.25 * widest / STEP).ceil() as usize).max(2);
    let skip = if closed { 0 } else { (widest / STEP).ceil() as usize };
    let along = |k: usize, side: fn(&(P, P)) -> P| -> f64 {
        (k - half..k + half)
            .map(|j| side(&found[j % n]).dist(side(&found[(j + 1) % n])))
            .sum()
    };
    let tight = (skip.max(half)..n.saturating_sub(skip.max(half))).any(|k| {
        let k = if closed { k + n } else { k };
        let (a, b) = (along(k, |r| r.0), along(k, |r| r.1));
        a.min(b) < INSIDE * a.max(b)
    });
    if tight {
        return None;
    }
    // What the rows cover, against the part itself.
    let covered = if closed {
        let a: Polyline = found.iter().map(|r| r.0).collect();
        let b: Polyline = found.iter().map(|r| r.1).collect();
        (area(&a) - area(&b)).abs()
    } else {
        let mut ring: Polyline = found.iter().map(|r| r.0).collect();
        ring.extend(found.iter().rev().map(|r| r.1));
        area(&ring)
    };
    let whole: f64 = comp
        .iter()
        .enumerate()
        .map(|(k, r)| if k == 0 { area(r) } else { -area(r) })
        .sum();
    if whole <= 0.0 || covered < COVERS * whole || covered * COVERS > whole {
        return None;
    }
    Some(rails_of(&found, closed))
}

/// A row meets the stroke's side within this of square (the cosine of
/// the angle between them) where it's across the stroke, side to side:
/// not in a round end, whose rows meet the end itself, at a slant.
const SQUARE: f64 = 0.42;

/// An open stroke's rows again, square to a middle line that goes
/// straight on through each end from where the stroke's sides stop: the
/// way the stroke was going there. (Its column's rows are square to a
/// line run on in the arc it was bending in, which covers a round end as
/// well as any other way through it; but what's left of the stroke when
/// it's narrowed follows that line, and would hook to one side.) `None`
/// if too little of it is side to side.
fn straight_ended(comp: &[Polyline], rows: &[(P, P)]) -> Option<Vec<(P, P)>> {
    // Which way the outline goes at a point on it.
    let along = |q: P| -> P {
        let mut best = (f64::MAX, P::new(1.0, 0.0));
        for ring in comp {
            for k in 0..ring.len() {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                let ab = b - a;
                let l2 = ab.dot(ab);
                if l2 < 1e-12 {
                    continue;
                }
                let t = ((q - a).dot(ab) / l2).clamp(0.0, 1.0);
                let d = q.dist(a + ab * t);
                if d < best.0 {
                    best = (d, ab.norm());
                }
            }
        }
        best.1
    };
    let square = |r: &(P, P)| {
        let w = r.0.dist(r.1);
        w > 1e-6 && {
            let n = (r.0 - r.1) * (1.0 / w);
            n.dot(along(r.0)).abs() < SQUARE && n.dot(along(r.1)).abs() < SQUARE
        }
    };
    // From the middle out each way, as far as they are.
    let mid = rows.len() / 2;
    if !square(&rows[mid]) {
        return None;
    }
    let (mut from, mut to) = (mid, mid);
    while from > 0 && square(&rows[from - 1]) {
        from -= 1;
    }
    while to + 1 < rows.len() && square(&rows[to + 1]) {
        to += 1;
    }
    let widest = rows.iter().map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
    let mut middle: Polyline = rows[from..=to].iter().map(|(a, b)| a.lerp(*b, 0.5)).collect();
    // (The way it was going over its last stretch, a third as long as
    // it's wide.)
    let back = ((widest / (3.0 * STEP)).ceil() as usize).max(2);
    if middle.len() < 2 * back + 2 {
        return None;
    }
    let n = middle.len();
    let ways = [
        (middle[0] - middle[back]).norm(),
        (middle[n - 1] - middle[n - 1 - back]).norm(),
    ];
    let far = widest + 4.0 * SLACK;
    middle.insert(0, middle[0] + ways[0] * far);
    middle.push(middle[n] + ways[1] * far);
    let line = Line::smooth(&middle, false, (SMOOTH * widest).max(2.0 * STEP))?;
    self::rows(comp, &line, far)
}

/// How far outside a stroke's own edges its [`limit`] lies where the
/// stroke is no wider than it may be, units: what's kept there is the
/// stroke's own outline, not the rows' ends.
const SLACK: f64 = 5.0;

/// What a stroke wider than `over` in places must keep inside of to be
/// no wider than `width` anywhere (as rings, to be filled even-odd):
/// where it's wider, `width` across, half to each side of its middle;
/// elsewhere a little outside it, and past its ends. `None` for a part
/// that isn't one stroke (see [`column`]), or is nowhere wider than
/// `over`.
pub fn limit(comp: &[Polyline], over: f64, width: f64) -> Option<Vec<Polyline>> {
    let rails = column(comp)?;
    let rows: Vec<(P, P)> = rails.a.iter().copied().zip(rails.b.iter().copied()).collect();
    if !rows.iter().any(|(a, b)| a.dist(*b) > over) {
        return None;
    }
    let rows = if rails.closed { rows } else { straight_ended(comp, &rows).unwrap_or(rows) };
    // Each row's ends moved along it. (A row with no length, at a pointed
    // end, lies as the nearest one that has.)
    let mut across: Vec<Option<P>> = rows
        .iter()
        .map(|(a, b)| (a.dist(*b) > 1e-6).then(|| (*a - *b).norm()))
        .collect();
    for k in 1..across.len() {
        across[k] = across[k].or(across[k - 1]);
    }
    for k in (0..across.len().saturating_sub(1)).rev() {
        across[k] = across[k].or(across[k + 1]);
    }
    let mut kept: Vec<(P, P)> = rows
        .iter()
        .zip(&across)
        .filter_map(|((a, b), n)| {
            let (mid, n) = (a.lerp(*b, 0.5), (*n)?);
            let half = (0.5 * a.dist(*b) + SLACK).min(0.5 * width);
            Some((mid + n * half, mid - n * half))
        })
        .collect();
    if kept.len() < 2 {
        return None;
    }
    if rails.closed {
        return Some(vec![
            kept.iter().map(|r| r.0).collect(),
            kept.iter().map(|r| r.1).collect(),
        ]);
    }
    // Past its ends: they're the stroke's own.
    let past = |end: (P, P), next: (P, P)| {
        let out = (end.0.lerp(end.1, 0.5) - next.0.lerp(next.1, 0.5)).norm() * SLACK;
        (end.0 + out, end.1 + out)
    };
    let n = kept.len();
    kept.insert(0, past(kept[0], kept[1]));
    kept.push(past(kept[n], kept[n - 1]));
    let mut ring: Polyline = kept.iter().map(|r| r.0).collect();
    ring.extend(kept.iter().rev().map(|r| r.1));
    Some(vec![ring])
}

#[cfg(test)]
mod tests {
    use super::super::satin;
    use super::*;
    use crate::geom::{FillRule, point_inside};

    /// A stroke `width` wide along an arc of radius `r` (units), with
    /// round ends or flat ones.
    fn arc(r: f64, width: f64, round: bool) -> Polyline {
        let (a0, a1) = (200f64.to_radians(), 340f64.to_radians());
        let at = |rad: f64, a: f64| P::new(rad * a.cos(), rad * a.sin());
        let mut pts: Polyline = (0..=60)
            .map(|i| at(r + width / 2.0, a0 + (a1 - a0) * i as f64 / 60.0))
            .collect();
        let cap = |pts: &mut Polyline, a: f64, from: f64| {
            if round {
                let c = at(r, a);
                for i in 1..16 {
                    let t = from + std::f64::consts::PI * i as f64 / 16.0;
                    pts.push(c + P::new(t.cos(), t.sin()) * (width / 2.0));
                }
            }
        };
        cap(&mut pts, a1, a1);
        pts.extend((0..=60).map(|i| at(r - width / 2.0, a1 - (a1 - a0) * i as f64 / 60.0)));
        cap(&mut pts, a0, a0 + std::f64::consts::PI);
        pts
    }

    /// A stroke `width` wide along one wave of a sine (72 mm long, 8 mm
    /// high), its ends round: where it ends, it's going straight.
    fn wave(width: f64) -> (Polyline, [P; 2], [P; 2]) {
        let at = |t: f64| P::new(720.0 * t, 80.0 * (std::f64::consts::TAU * t).sin());
        let (n, half) = (120, width / 2.0);
        let side = |k: usize, sign: f64| {
            let t = k as f64 / n as f64;
            let d = (at(t + 1e-4) - at(t - 1e-4)).norm();
            at(t) + d.perp() * (sign * half)
        };
        let mut pts: Polyline = (0..=n).map(|k| side(k, 1.0)).collect();
        let ways = [(at(0.0) - at(1e-4)).norm(), (at(1.0) - at(1.0 - 1e-4)).norm()];
        // (Round the end's far side: the way the stroke is going there.)
        let cap = |pts: &mut Polyline, c: P, from: P, way: P| {
            let turn = if from.rotate(0.0, 1.0).dot(way) > 0.0 { 1.0 } else { -1.0 };
            for i in 1..16 {
                let (sin, cos) = (turn * std::f64::consts::PI * i as f64 / 16.0).sin_cos();
                pts.push(c + from.rotate(cos, sin));
            }
        };
        cap(&mut pts, at(1.0), side(n, 1.0) - at(1.0), ways[1]);
        pts.extend((0..=n).rev().map(|k| side(k, -1.0)));
        cap(&mut pts, at(0.0), side(0, -1.0) - at(0.0), ways[0]);
        (pts, [at(0.0), at(1.0)], ways)
    }

    #[test]
    fn a_bent_strokes_middle_line_is_in_its_middle_from_end_to_end() {
        // Three quarters of a ring, 22 mm to its middle and 11 mm wide,
        // its ends cut square.
        let (r, w, sweep) = (220.0, 110.0, 1.5 * std::f64::consts::PI);
        let at = |rad: f64, k: usize| {
            let a = sweep * k as f64 / 90.0;
            P::new(rad * a.cos(), rad * a.sin())
        };
        let ring: Polyline = (0..=90)
            .map(|k| at(r + w / 2.0, k))
            .chain((0..=90).rev().map(|k| at(r - w / 2.0, k)))
            .collect();
        let line = middle_line(std::slice::from_ref(&ring)).expect("a stroke has one");
        // In the middle to a twentieth of a millimetre all the way: not
        // drawn in round the bend, nor off to a corner of an end, nor on
        // straight where the shape goes on bending.
        for q in &line {
            assert!((q.len() - r).abs() < 0.5, "{q:?} is {} from the middle", q.len() - r);
        }
        // And all the way: to within half a millimetre of each end.
        let along = |q: P| q.y.atan2(q.x).rem_euclid(std::f64::consts::TAU) * r;
        let (first, last) = (line[0], line[line.len() - 1]);
        let (near, far) = (along(first).min(along(last)), along(first).max(along(last)));
        assert!(near < 5.0 || near > std::f64::consts::TAU * r - 5.0, "{near}");
        assert!((far - sweep * r).abs() < 5.0 || far > std::f64::consts::TAU * r - 5.0, "{far}");
    }

    /// The way through a shape as an angle in degrees (0 to 180), if
    /// it's straight.
    fn straight(ring: &Polyline) -> Option<f64> {
        let line = way_through(std::slice::from_ref(ring)).expect("a way through");
        (line.len() == 2).then(|| {
            let d = line[1] - line[0];
            d.y.atan2(d.x).to_degrees().rem_euclid(180.0)
        })
    }

    fn turned(ring: &Polyline, deg: f64) -> Polyline {
        let (sin, cos) = deg.to_radians().sin_cos();
        ring.iter().map(|q| P::new(q.x * cos - q.y * sin, q.x * sin + q.y * cos)).collect()
    }

    /// A box `w` by `h`, a point every 2 mm of its sides (as a drawn
    /// shape's outline has).
    fn boxed(w: f64, h: f64) -> Polyline {
        let side = |a: P, b: P| {
            let n = (a.dist(b) / 20.0).ceil() as usize;
            (0..n).map(move |k| a.lerp(b, k as f64 / n as f64))
        };
        let c = [P::new(0.0, 0.0), P::new(w, 0.0), P::new(w, h), P::new(0.0, h)];
        (0..4).flat_map(|k| side(c[k], c[(k + 1) % 4])).collect()
    }

    #[test]
    fn a_shape_with_no_bends_to_follow_is_sewn_straight_the_long_way() {
        let near = |got: Option<f64>, want: f64, what: &str| {
            let got = got.unwrap_or_else(|| panic!("{what}: a bent line"));
            let off = (got - want).abs().min(180.0 - (got - want).abs());
            assert!(off < 0.5, "{what}: {got}, not {want}");
        };
        // A square: level (not corner to corner, the longest way through
        // its triangles). Rectangles a little or a lot longer than wide:
        // along the long side. And turned, the way they're turned.
        near(straight(&boxed(500.0, 500.0)), 0.0, "square");
        near(straight(&boxed(520.0, 470.0)), 0.0, "52 x 47");
        near(straight(&boxed(470.0, 520.0)), 90.0, "47 x 52");
        near(straight(&boxed(600.0, 400.0)), 0.0, "60 x 40");
        near(straight(&boxed(1200.0, 400.0)), 0.0, "120 x 40");
        near(straight(&turned(&boxed(500.0, 500.0), 30.0)), 30.0, "square turned");
        near(straight(&turned(&boxed(520.0, 470.0), 20.0)), 20.0, "52 x 47 turned");
        near(straight(&turned(&boxed(900.0, 300.0), 140.0)), 140.0, "90 x 30 turned");
        // A disc: level, whatever its outline's points make of it. An
        // oval: along it.
        let oval = |rx: f64, ry: f64| -> Polyline {
            (0..90).map(|k| (k as f64 * 4.0 + 1.3).to_radians()).map(|a| P::new(rx * a.cos(), ry * a.sin())).collect()
        };
        near(straight(&oval(300.0, 300.0)), 0.0, "disc");
        near(straight(&turned(&oval(400.0, 250.0), 60.0)), 60.0, "oval");
        // A triangle wider than it's tall, and a star, which has arms and
        // no one way along it: straight too.
        let triangle = vec![P::new(0.0, 700.0), P::new(800.0, 700.0), P::new(400.0, 0.0)];
        near(straight(&triangle), 0.0, "triangle");
        let star: Polyline = (0..10)
            .map(|k| {
                let (a, r) = ((k as f64 * 36.0 - 90.0).to_radians(), if k % 2 == 0 { 600.0 } else { 240.0 });
                P::new(r * a.cos(), r * a.sin())
            })
            .collect();
        assert!(straight(&star).is_some(), "star");
    }

    #[test]
    fn a_shape_that_bends_is_followed_round_its_bends() {
        // An L of two arms 3 cm wide, and a wave: a line of many points,
        // in the middle of the shape.
        let ell = vec![
            P::new(0.0, 0.0),
            P::new(300.0, 0.0),
            P::new(300.0, 600.0),
            P::new(900.0, 600.0),
            P::new(900.0, 900.0),
            P::new(0.0, 900.0),
        ];
        let ell: Polyline = (0..ell.len())
            .flat_map(|k| {
                let (a, b) = (ell[k], ell[(k + 1) % ell.len()]);
                let n = (a.dist(b) / 20.0).ceil() as usize;
                (0..n).map(move |j| a.lerp(b, j as f64 / n as f64))
            })
            .collect();
        let line = way_through(std::slice::from_ref(&ell)).expect("a way through");
        assert!(line.len() > 10, "{} points", line.len());
        let (first, last) = (line[0], line[line.len() - 1]);
        let ends = [P::new(150.0, 0.0), P::new(900.0, 750.0)];
        assert!(
            (first.dist(ends[0]) < 40.0 && last.dist(ends[1]) < 40.0)
                || (first.dist(ends[1]) < 40.0 && last.dist(ends[0]) < 40.0),
            "from {first:?} to {last:?}"
        );
        let (ring, ends, _) = wave(90.0);
        let line = way_through(std::slice::from_ref(&ring)).expect("a way through");
        assert!(line.len() > 10, "{} points", line.len());
        let reach = line[0].dist(line[line.len() - 1]);
        assert!(reach > 0.8 * ends[0].dist(ends[1]), "{reach}");
    }

    #[test]
    fn a_stroke_is_limited_to_a_width_about_its_middle_right_to_its_ends() {
        for width in [90.0, 140.0, 200.0] {
            let (ring, ends, ways) = wave(width);
            let within = limit(std::slice::from_ref(&ring), 80.0, 78.0).expect("a stroke");
            let inside = |q: P| point_inside(&within, FillRule::EvenOdd, q);
            // The middle of it, and all the way to the tip of each round
            // end, the way it was going there (not off to one side, as a
            // line run on in the bend before would be).
            for t in [0.1, 0.25, 0.5, 0.75, 0.9] {
                let q = P::new(720.0 * t, 80.0 * (std::f64::consts::TAU * t).sin());
                assert!(inside(q), "{width}: its middle at {t}");
            }
            for (end, way) in ends.iter().zip(ways) {
                for far in [0.0, 0.5, 0.9] {
                    let q = *end + way * (far * width / 2.0);
                    assert!(inside(q), "{width}: {far} of the way to an end's tip");
                }
                // 78 across there, no more: not what's 5 mm to the side.
                for sign in [-1.0, 1.0] {
                    assert!(!inside(*end + way.perp() * (sign * 50.0)), "{width}: beside an end");
                }
            }
        }
        // No wider anywhere than it may be: nothing to keep inside of.
        assert!(limit(std::slice::from_ref(&wave(70.0).0), 80.0, 78.0).is_none());
    }

    fn lean(r: &Rails) -> f64 {
        satin::lean(std::slice::from_ref(r))
    }

    #[test]
    fn a_wide_stroke_is_a_column_of_rows_square_to_it() {
        for (width, round) in [(140.0, true), (200.0, true), (140.0, false), (90.0, true)] {
            let comp = vec![arc(300.0, width, round)];
            let r = column(&comp).unwrap_or_else(|| panic!("{width} {round}: no column"));
            assert!(!r.closed);
            let ps = satin::pairs(&r, 10.0);
            let widest = ps.iter().map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
            assert!(
                (widest - width).abs() < 0.03 * width,
                "{width} {round}: rows up to {widest:.1} long"
            );
            // Each square to the stroke: along a radius of its arc.
            for (a, b) in ps.iter().filter(|(a, b)| a.dist(*b) > 0.5 * width) {
                let (out, row) = (a.lerp(*b, 0.5).norm(), (*b - *a).norm());
                let off = cross(out, row).atan2(out.dot(row).abs()).to_degrees();
                assert!(off.abs() < 4.0, "{width} {round}: a row {off:.1}° off square");
            }
            // Every row inside the stroke, end to end.
            for (a, b) in &ps {
                for t in [0.1, 0.5, 0.9] {
                    assert!(
                        point_inside(&comp, FillRule::EvenOdd, a.lerp(*b, t)),
                        "{width} {round}: a row leaves it"
                    );
                }
            }
        }
    }

    #[test]
    fn rows_shorten_into_a_round_end_and_lie_along_a_flat_one() {
        let end = |r: &Rails| r.a[0].dist(r.b[0]).max(r.a[r.a.len() - 1].dist(r.b[r.b.len() - 1]));
        let round = column(&[arc(300.0, 140.0, true)]).unwrap();
        assert!(end(&round) < 10.0, "a round end comes to a point: {:.1}", end(&round));
        // (All of a flat end within a stitch of it: 0.3 mm.)
        let flat = column(&[arc(300.0, 140.0, false)]).unwrap();
        let ps = satin::pairs(&flat, 1.0);
        let full = ps.iter().position(|(a, b)| a.dist(*b) > 0.98 * 140.0).expect("a full row");
        let in_from_end = ps[0].0.lerp(ps[0].1, 0.5).dist(ps[full].0.lerp(ps[full].1, 0.5));
        assert!(in_from_end < 75.0, "{in_from_end:.1}");
        let end_face = 200f64.to_radians();
        let last = ps[full].0.lerp(ps[full].1, 0.5);
        let short = (last.y.atan2(last.x).rem_euclid(std::f64::consts::TAU) - end_face).abs() * 300.0;
        let short = short.min((last.y.atan2(last.x).rem_euclid(std::f64::consts::TAU) - 340f64.to_radians()).abs() * 300.0);
        assert!(short < 5.0, "the first full row is {short:.1} from the flat end");
    }

    #[test]
    fn a_thick_ring_is_rows_all_the_way_round() {
        let circle = |r: f64| -> Polyline {
            (0..96)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 96.0;
                    P::new(r * a.cos(), r * a.sin())
                })
                .collect()
        };
        let r = column(&[circle(400.0), circle(260.0)]).expect("a column");
        assert!(r.closed);
        assert!(lean(&r) < 3.0, "{:.1}", lean(&r));
    }

    #[test]
    fn a_disc_with_a_small_hole_is_not_a_column() {
        let circle = |r: f64| -> Polyline {
            (0..96)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 96.0;
                    P::new(r * a.cos(), r * a.sin())
                })
                .collect()
        };
        assert!(column(&[circle(300.0), circle(40.0)]).is_none());
    }

    #[test]
    fn a_patch_is_not_a_column() {
        let disc: Polyline = (0..64)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 64.0;
                P::new(150.0 * a.cos(), 150.0 * a.sin())
            })
            .collect();
        assert!(column(&[disc]).is_none(), "a disc");
        let square = vec![
            P::new(0.0, 0.0),
            P::new(300.0, 0.0),
            P::new(300.0, 300.0),
            P::new(0.0, 300.0),
        ];
        assert!(column(&[square]).is_none(), "a square");
        // A T, a bar across a stem, each 12 mm wide: two strokes.
        let t = vec![
            P::new(0.0, 0.0),
            P::new(600.0, 0.0),
            P::new(600.0, 120.0),
            P::new(360.0, 120.0),
            P::new(360.0, 600.0),
            P::new(240.0, 600.0),
            P::new(240.0, 120.0),
            P::new(0.0, 120.0),
        ];
        assert!(column(&[t]).is_none(), "a T");
    }
}
