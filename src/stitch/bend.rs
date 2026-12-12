//! Turning the stitches of a column that's already been found: each line
//! drawn across it is where a stitch is to lie, and the ones around it turn
//! to meet it, less and less as far as the next line or the column's end.
//!
//! The column itself is as it was. A row of it is told by how far along the
//! center it is (`s`) and how far its far end is ahead of square there
//! (`by`, each way): the row from rail a at `s - by` to rail b at `s + by`.
//! Lines give `by` where they are, it's in proportion between them, and
//! nothing at an open column's ends. So a line along a stitch that's there
//! changes nothing, and rows never cross while `by` changes by less than
//! one for each unit along.
use super::satin::{Along, Rails, pairs};
use crate::geom::{FillRule, P, Polyline, cross, point_inside};

/// The most the lean may change by for each unit along: short of one,
/// where the stitches would all start from the same point.
const TURN_MOST: f64 = 0.85;
/// Less than this and the column is as it was, units.
const STILL: f64 = 1e-3;

/// Where a line crosses a column: how far along it, and how far ahead of
/// square the line's far end is (see the module).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// How much of the line as drawn is over the column, units.
    pub over: f64,
    pub at: f64,
    pub by: f64,
}

#[derive(Clone, Copy, Debug)]
enum Edge {
    A(f64),
    B(f64),
    /// An open column's end.
    Cap,
}

/// Where the line through `m` along `d` (one unit long) meets the column's
/// edges, in order along it.
fn edges(r: &Rails, m: P, d: P) -> Vec<(f64, Edge)> {
    let mut out = Vec::new();
    let mut meet = |p: P, q: P, edge: &dyn Fn(f64) -> Edge| {
        let e = q - p;
        let den = cross(d, e);
        if den.abs() <= 1e-9 {
            return;
        }
        let u = cross(p - m, d) / den;
        if (-1e-9..=1.0 + 1e-9).contains(&u) {
            out.push((cross(p - m, e) / den, edge(u.clamp(0.0, 1.0))));
        }
    };
    for (rail, of_a) in [(&r.a, true), (&r.b, false)] {
        let mut along = 0.0;
        for w in rail.windows(2) {
            let len = w[0].dist(w[1]);
            meet(w[0], w[1], &|u| if of_a { Edge::A(along + u * len) } else { Edge::B(along + u * len) });
            along += len;
        }
    }
    if !r.closed
        && let (Some(&a0), Some(&b0), Some(&a1), Some(&b1)) = (r.a.first(), r.b.first(), r.a.last(), r.b.last())
    {
        meet(a0, b0, &|_| Edge::Cap);
        meet(a1, b1, &|_| Edge::Cap);
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

fn crossing(al: &Along, e: (Edge, Edge)) -> Option<(f64, f64)> {
    let (sa, sb) = match e {
        (Edge::A(a), Edge::B(b)) | (Edge::B(b), Edge::A(a)) => (a, b),
        _ => return None,
    };
    let (u, mut w) = al.center_of(sa, sb);
    let total = al.total();
    if al.closed && total > 0.0 {
        // (The short way round.)
        w -= ((w - u) / total).round() * total;
        return Some((((u + w) * 0.5).rem_euclid(total), (w - u) * 0.5));
    }
    Some(((u + w) * 0.5, (w - u) * 0.5))
}

/// Where the line `p` crosses `r`, at the stretch of it most of the line
/// was drawn over; `None` if it isn't over it. One that runs out along the
/// column instead of across it is taken for the nearest to it that does.
pub fn across(r: &Rails, p: [P; 2]) -> Option<Crossing> {
    let len = p[0].dist(p[1]);
    if len <= 1e-6 || !len.is_finite() {
        return None;
    }
    let d = (p[1] - p[0]) * (1.0 / len);
    let hits = edges(r, p[0], d);
    let rings = r.outline();
    let (over, lo, hi, e) = hits
        .windows(2)
        .filter_map(|w| {
            let (t0, t1) = (w[0].0, w[1].0);
            let over = t1.min(len) - t0.max(0.0);
            (over > 0.5 && point_inside(&rings, FillRule::EvenOdd, p[0] + d * ((t0 + t1) * 0.5)))
                .then_some((over, t0, t1, (w[0].1, w[1].1)))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))?;
    let al = Along::new(r)?;
    if let Some((at, by)) = crossing(&al, e) {
        return Some(Crossing { over, at, by });
    }
    // Turned about its middle toward the stitch that's there, as little as
    // brings its ends out on either side.
    let m = p[0] + d * ((lo.max(0.0) + hi.min(len)) * 0.5);
    let far = |q: P, (a, b): (P, P)| {
        let e = b - a;
        let t = if e.dot(e) > 1e-12 { ((q - a).dot(e) / e.dot(e)).clamp(0.0, 1.0) } else { 0.0 };
        a.lerp(b, t).dist(q)
    };
    let row = pairs(r, 2.0).into_iter().min_by(|x, y| far(m, *x).total_cmp(&far(m, *y)))?;
    let row = row.1 - row.0;
    let mut turn = cross(d, row).atan2(d.dot(row));
    if turn.abs() > std::f64::consts::FRAC_PI_2 {
        turn -= std::f64::consts::PI.copysign(turn);
    }
    let turned = |k: f64| {
        let (s, c) = (turn * k).sin_cos();
        let d = P::new(d.x * c - d.y * s, d.x * s + d.y * c);
        let hits = edges(r, m, d);
        let k = hits.partition_point(|h| h.0 < 0.0);
        let (before, after) = (hits.get(k.checked_sub(1)?)?, hits.get(k)?);
        crossing(&al, (before.1, after.1))
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    let mut best = turned(1.0)?;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        match turned(mid) {
            Some(found) => (best, hi) = (found, mid),
            None => lo = mid,
        }
    }
    Some(Crossing { over, at: best.0, by: best.1 })
}

/// How far apart two places along `al` are.
fn apart(al: &Along, x: f64, y: f64) -> f64 {
    let d = (x - y).abs();
    if al.closed { d.min(al.total() - d).max(0.0) } else { d }
}

/// Whether the two lines cross, or meet, within the column.
pub fn crossed(r: &Rails, x: Crossing, y: Crossing) -> bool {
    Along::new(r).is_some_and(|al| (x.by - y.by).abs() >= apart(&al, x.at, y.at) - 0.5)
}

/// `r` with its stitches turned to lie along `lines`, the ones that matter
/// most first: where two can't both be kept to, the later gives way, and
/// one leans no further than its room allows.
pub fn bent(r: &Rails, lines: &[Crossing]) -> Rails {
    let Some(al) = Along::new(r) else { return r.clone() };
    let total = al.total();
    let mut knots: Vec<(f64, f64)> = Vec::new();
    for l in lines {
        if knots.iter().any(|k| apart(&al, k.0, l.at) < 1.0) {
            continue;
        }
        let (mut lo, mut hi) = (-total * 0.5, total * 0.5);
        if !r.closed {
            let room = l.at.min(total - l.at).max(0.0) * TURN_MOST;
            (lo, hi) = (-room, room);
        }
        for k in &knots {
            let room = apart(&al, k.0, l.at) * TURN_MOST;
            (lo, hi) = (lo.max(k.1 - room), hi.min(k.1 + room));
        }
        knots.push((l.at, if lo <= hi { l.by.clamp(lo, hi) } else { (lo + hi) * 0.5 }));
    }
    if knots.iter().all(|k| k.1.abs() < STILL) {
        return r.clone();
    }
    knots.sort_by(|x, y| x.0.total_cmp(&y.0));
    if r.closed {
        // (All the way round: the lean where it starts is between the
        // last line's and the first's.)
        let (first, last) = (knots[0], knots[knots.len() - 1]);
        let gap = first.0 + total - last.0;
        let by = if gap > 1e-9 { last.1 + (first.1 - last.1) * (total - last.0) / gap } else { first.1 };
        knots.insert(0, (0.0, by));
        knots.push((total, by));
    } else {
        knots.insert(0, (0.0, 0.0));
        knots.push((total, 0.0));
    }
    knots.dedup_by(|b, a| b.0 - a.0 < 1e-9);
    // Along each stretch both rails are followed in proportion between
    // the places where either had been tied to the other.
    let mut ties: Vec<(f64, f64)> = Vec::new();
    for w in knots.windows(2) {
        let ((c0, h0), (c1, h1)) = (w[0], w[1]);
        let k = (h1 - h0) / (c1 - c0);
        let mut at = vec![c0];
        for &x in al.places() {
            for x in if r.closed { vec![x - total, x, x + total] } else { vec![x] } {
                // s - by(s) = x, and s + by(s) = x.
                at.push((x + h0 - k * c0) / (1.0 - k));
                at.push((x - h0 + k * c0) / (1.0 + k));
            }
        }
        at.retain(|s| *s >= c0 && *s < c1);
        at.sort_by(f64::total_cmp);
        ties.extend(at.into_iter().map(|s| {
            let by = h0 + k * (s - c0);
            (al.arcs_round(s - by).0, al.arcs_round(s + by).1)
        }));
    }
    let start = if r.closed { ties[0] } else { (0.0, 0.0) };
    let from = |rail: &Polyline, at: f64| if at.abs() < 1e-9 { rail.clone() } else { starting(rail, at) };
    Rails {
        a: from(&r.a, start.0),
        b: from(&r.b, start.1),
        closed: r.closed,
        sync: ties.into_iter().map(|(a, b)| (a - start.0, b - start.1)).filter(|t| t.0 > 1e-6 && t.1 > 1e-6).collect(),
    }
}

/// A closed rail from `at` along it, all the way round.
fn starting(rail: &Polyline, at: f64) -> Polyline {
    let len = crate::geom::polyline_length(rail);
    if len <= 1e-9 {
        return rail.clone();
    }
    let at = at.rem_euclid(len);
    let mut along = 0.0;
    for (i, w) in rail.windows(2).enumerate() {
        let step = w[0].dist(w[1]);
        if along + step >= at && step > 0.0 {
            let p = w[0].lerp(w[1], (at - along) / step);
            let mut out = vec![p];
            out.extend_from_slice(&rail[i + 1..]);
            // (Its first point and its last are the same.)
            out.extend_from_slice(&rail[1..=i]);
            out.push(p);
            out.dedup_by(|a, b| a.dist(*b) < 1e-9);
            return out;
        }
        along += step;
    }
    rail.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 mm long, 2 mm wide, rail a along the top.
    fn bar() -> Rails {
        Rails {
            a: vec![P::new(0.0, 0.0), P::new(100.0, 0.0)],
            b: vec![P::new(0.0, 20.0), P::new(100.0, 20.0)],
            closed: false,
            sync: Vec::new(),
        }
    }
    fn ring() -> Rails {
        let round = |r: f64| (0..=72).map(|k| (k % 72) as f64 * std::f64::consts::TAU / 72.0).map(|t| P::new(r * t.cos(), r * t.sin())).collect();
        Rails { a: round(50.0), b: round(35.0), closed: true, sync: Vec::new() }
    }
    fn turned(r: &Rails, lines: &[[P; 2]]) -> Rails {
        bent(r, &lines.iter().filter_map(|&l| across(r, l)).collect::<Vec<_>>())
    }
    /// How far the row nearest the middle of `l` is from lying along it.
    fn off(r: &Rails, l: [P; 2]) -> f64 {
        let m = l[0].lerp(l[1], 0.5);
        let (a, b) = pairs(r, 0.5).into_iter().min_by(|x, y| x.0.lerp(x.1, 0.5).dist(m).total_cmp(&y.0.lerp(y.1, 0.5).dist(m))).unwrap();
        (b - a).norm().dot((l[1] - l[0]).norm()).abs().min(1.0).acos().to_degrees()
    }

    #[test]
    fn a_line_turns_the_stitches_it_crosses_whichever_way_its_drawn() {
        for r in [bar(), super::super::satin::reversed(&bar())] {
            // (Its ends outside the column, and one inside it.)
            for l in [[P::new(40.0, -30.0), P::new(60.0, 50.0)], [P::new(48.0, 2.0), P::new(60.0, 50.0)]] {
                for l in [l, [l[1], l[0]]] {
                    let to = turned(&r, &[l]);
                    let mid = across(&r, l).unwrap();
                    let (a, b) = pairs(&to, 0.25).into_iter().min_by(|x, y| (x.0.lerp(x.1, 0.5).x - 50.0).abs().total_cmp(&(y.0.lerp(y.1, 0.5).x - 50.0).abs())).unwrap();
                    assert!((b - a).norm().dot((l[1] - l[0]).norm()).abs() > 0.995, "{a:?} {b:?} {mid:?}");
                    let rows = pairs(&to, 1.0);
                    assert!(rows[0].0.dist(rows[0].1) < 20.01, "square at its ends");
                    assert!(rows.windows(2).all(|w| (w[1].0.x - w[0].0.x) * (w[1].1.x - w[0].1.x) > 0.0), "none cross");
                }
            }
        }
    }

    #[test]
    fn a_line_along_a_stitch_changes_nothing() {
        for r in [bar(), ring()] {
            let lines: Vec<[P; 2]> = pairs(&r, 10.0).iter().skip(1).step_by(3).map(|&(a, b)| [a, b]).collect();
            let to = turned(&r, &lines);
            assert_eq!((&to.a, &to.b, &to.sync), (&r.a, &r.b, &r.sync));
        }
    }

    #[test]
    fn one_line_stays_between_its_neighbours_round_a_ring() {
        let r = ring();
        let at = |t: f64, lean: f64| {
            let (o, d) = (P::new(t.cos(), t.sin()) * 42.5, P::new((t + lean).cos(), (t + lean).sin()) * 15.0);
            [o - d, o + d]
        };
        // (One where the ring starts, so it starts elsewhere.)
        for t in [0.0, 0.02, 2.0] {
            let lines = [at(t, 0.6), at(t + 1.0, 0.0), at(t - 1.0, 0.0)];
            let to = turned(&r, &lines);
            assert!(off(&to, lines[0]) < 4.0, "{t}: {}", off(&to, lines[0]));
            assert!(off(&to, at(t + 3.0, 0.0)) < 1.5, "{t}: {}", off(&to, at(t + 3.0, 0.0)));
            assert!(to.a[0].dist(*to.a.last().unwrap()) < 1e-9 && to.b[0].dist(*to.b.last().unwrap()) < 1e-9);
            let len = |p: &Polyline| crate::geom::polyline_length(p);
            assert!((len(&to.a) - len(&r.a)).abs() < 1e-6);
        }
    }

    #[test]
    fn one_too_steep_turns_them_as_far_as_they_go() {
        let r = bar();
        // Along the column, and out through its end.
        for l in [[P::new(20.0, 9.0), P::new(80.0, 12.0)], [P::new(50.0, 5.0), P::new(130.0, 12.0)]] {
            let to = turned(&r, &[l]);
            let rows = pairs(&to, 1.0);
            let most = rows.iter().map(|(a, b)| (b.x - a.x).abs()).fold(0.0, f64::max);
            assert!(most > 15.0, "{most}");
            assert!(rows.windows(2).all(|w| w[1].0.x > w[0].0.x && w[1].1.x > w[0].1.x));
        }
        assert!(across(&r, [P::new(0.0, 40.0), P::new(100.0, 40.0)]).is_none(), "not over it");
    }

    #[test]
    fn crossed_lines_still_make_a_column() {
        let r = bar();
        let lines = [[P::new(30.0, -5.0), P::new(70.0, 25.0)], [P::new(70.0, -5.0), P::new(30.0, 25.0)], [P::new(75.0, -5.0), P::new(45.0, 25.0)]];
        let c: Vec<Crossing> = lines.iter().map(|&l| across(&r, l).unwrap()).collect();
        assert!(crossed(&r, c[0], c[1]) && crossed(&r, c[0], c[2]));
        let rows = pairs(&bent(&r, &c), 1.0);
        assert!(rows.windows(2).all(|w| w[1].0.x >= w[0].0.x && w[1].1.x >= w[0].1.x));
    }
}
