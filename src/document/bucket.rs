//! The Paint Bucket: a new filled shape of an area that other objects
//! enclose, found as Photoshop's bucket finds what it pours into. A
//! traced outline is a shape in its own right (a ring of satin, say), and
//! what it runs round (a face, inside a head) is no shape at all, only the
//! fabric showing through: here it becomes one, to give a fill or a
//! couching of its own.
//!
//! The objects sewn over what's clicked on are ink: a fill its area, a
//! line the band its stroke covers. What's clicked on, an object behind an
//! outline or bare fabric, is the ground, and nothing under it shows there
//! ([`Document::bucket_ground`]). What's enclosed is each part of the plane
//! outside all the ink that doesn't reach out past it. Gaps narrower than a set width
//! are bridged first, so a hairline break in a traced outline doesn't let
//! the paint out; the area's corners are left as sharp as the ink's.

use super::Document;
use super::build::{Made, area_of, extent, fit, meet, op, parts_kept, slight};
use crate::boolean::{self, PathOp};
use crate::geom::{Bounds, FillRule, P, Polyline, point_inside};
use crate::params::{Kind, Params};
use anyhow::{Result, bail};

/// How far outside the ink the frame round it lies (units): what's
/// between the two is the outside, which the bucket doesn't pour into.
const MARGIN: f64 = 20.0;

/// How much farther apart two places may be and still be as near (units).
const AS_NEAR: f64 = 0.5;

/// The nearest points of two areas' outlines (units), one on each, if
/// they're within `most` of each other. Where they're as near at several
/// places, as two edges side by side are all along, it's the one farthest
/// from `mid`, the middle of the gap: at its mouth, not inside it.
fn nearest(a: &[Polyline], b: &[Polyline], most: f64, mid: P) -> Option<(P, P)> {
    // Each side's lines by the squares `most` wide they pass through: a
    // point has only those round its own to look at.
    let square = |v: f64| (v / most).floor() as i64;
    let index = |rings: &[Polyline]| {
        let mut at: std::collections::HashMap<(i64, i64), Vec<(P, P)>> = std::collections::HashMap::new();
        for r in rings {
            for k in 0..r.len() {
                let (s, e) = (r[k], r[(k + 1) % r.len()]);
                for x in square(s.x.min(e.x))..=square(s.x.max(e.x)) {
                    for y in square(s.y.min(e.y))..=square(s.y.max(e.y)) {
                        at.entry((x, y)).or_default().push((s, e));
                    }
                }
            }
        }
        at
    };
    let mut least = most;
    let mut found: Vec<(f64, P, P)> = Vec::new();
    let mut from = |x: &[Polyline], y: &[Polyline], flip: bool| {
        let at = index(y);
        for &p in x.iter().flatten() {
            let (cx, cy) = (square(p.x), square(p.y));
            for near in (cx - 1..=cx + 1).flat_map(|i| (cy - 1..=cy + 1).map(move |j| (i, j))) {
                for &(s, e) in at.get(&near).into_iter().flatten() {
                    let se = e - s;
                    let l2 = se.dot(se);
                    let t = if l2 > 0.0 { ((p - s).dot(se) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let q = s + se * t;
                    let d = p.dist(q);
                    if d <= least + AS_NEAR && d <= most {
                        least = least.min(d);
                        found.push(if flip { (d, q, p) } else { (d, p, q) });
                    }
                }
            }
        }
    };
    from(a, b, false);
    from(b, a, true);
    let mut best: Option<(f64, P, P)> = None;
    for (d, p, q) in found {
        let out = p.lerp(q, 0.5).dist(mid);
        if d <= least + AS_NEAR && best.is_none_or(|b| out > b.0 + 1e-6) {
            best = Some((out, p, q));
        }
    }
    best.map(|(_, p, q)| (p, q))
}

/// An area to be cut to one small box after another. Each is cut not from
/// all of it but from the part in a box about twice as big, cut from one
/// twice as big again, and kept for the next one near there.
struct Cuts<'a> {
    all: &'a [Polyline],
    lo: P,
    size: f64,
    kept: std::cell::RefCell<std::collections::HashMap<(u32, i64, i64), std::rc::Rc<Vec<Polyline>>>>,
}

impl<'a> Cuts<'a> {
    /// `all`: clean rings.
    fn new(all: &'a [Polyline]) -> Self {
        let (lo, hi) = extent(all);
        Cuts { all, lo, size: (hi.x - lo.x).max(hi.y - lo.y).max(1.0), kept: Default::default() }
    }

    /// The part in the square at `(x, y)` of those `size / 2^level` apart,
    /// each twice as wide as they are apart.
    fn square(&self, level: u32, x: i64, y: i64) -> std::rc::Rc<Vec<Polyline>> {
        if let Some(c) = self.kept.borrow().get(&(level, x, y)) {
            return c.clone();
        }
        let s = self.size / f64::from(1u32 << level);
        let min = P::new(self.lo.x + x as f64 * s, self.lo.y + y as f64 * s);
        let max = P::new(min.x + 2.0 * s, min.y + 2.0 * s);
        let cut = if level == 0 {
            boolean::clip_normalized_to_rect(self.all, min, max)
        } else {
            let wider = self.square(level - 1, x.div_euclid(2), y.div_euclid(2));
            boolean::clip_normalized_to_rect(&wider, min, max)
        };
        let cut = std::rc::Rc::new(cut);
        self.kept.borrow_mut().insert((level, x, y), cut.clone());
        cut
    }

    /// The part in the box `min`–`max`.
    fn within(&self, min: P, max: P) -> Vec<Polyline> {
        let w = (max.x - min.x).max(max.y - min.y).max(self.size / 1024.0);
        if w >= self.size {
            return boolean::clip_normalized_to_rect(self.all, min, max);
        }
        let level = (self.size / w).log2().floor() as u32;
        let s = self.size / f64::from(1u32 << level);
        let at = |v: f64, lo: f64| ((v - lo) / s).floor() as i64;
        let near = self.square(level, at(min.x, self.lo.x), at(min.y, self.lo.y));
        if near.is_empty() { Vec::new() } else { boolean::clip_normalized_to_rect(&near, min, max) }
    }
}

/// Whether to give up: what's being worked out isn't wanted any more.
pub type Stop<'a> = &'a dyn Fn() -> bool;

/// How near the ink is taken to touch an area (units).
const TOUCH: f64 = 0.5;

/// How far past an area's box its ground may reach and still be taken to
/// stop inside it (units): a fill poured there runs a little under what's
/// round it, as far as the bucket's overlap has it go.
const INSIDE: f64 = 21.0;

/// How wide a bridge across a gap is (units).
const BRIDGE: f64 = 2.0;

/// The bridges across the gaps (under `gap` units) that the ink round
/// `zone` leaves, ink within `reach` of it: a thin straight line across
/// from one side to the other where they come nearest, for each two
/// stretches of ink round it.
fn bridges_round(zone: &[Polyline], ink: &Cuts, reach: f64, gap: f64) -> Vec<Polyline> {
    let (a, b) = extent(zone);
    let pad = reach + 1.0;
    let near = ink.within(P::new(a.x - pad, a.y - pad), P::new(b.x + pad, b.y + pad));
    if near.is_empty() {
        return Vec::new();
    }
    let around = boolean::offset_round(zone, FillRule::EvenOdd, reach);
    let sides: Vec<Vec<Polyline>> =
        boolean::parts(&op(&around, &near, PathOp::Intersect), FillRule::EvenOdd)
            .into_iter()
            .filter(|c| area_of(c) > 0.05)
            .collect();
    let mut out = Vec::new();
    for i in 0..sides.len() {
        for j in i + 1..sides.len() {
            let Some((p, q)) = nearest(&sides[i], &sides[j], gap + 2.0, a.lerp(b, 0.5)) else {
                continue;
            };
            // (From inside the ink on one side to inside it on the other,
            // so nothing leaks past either end.)
            let along = q - p;
            let over = along * (BRIDGE / along.len().max(1e-9));
            out.extend(boolean::brush_area(&[p - over, q + over], BRIDGE));
        }
    }
    out
}

/// What closes the gaps under `gap` units in `ink` (clean rings): a thin
/// straight bridge across each, where its two sides come nearest, and
/// nothing more. (Ink grown and shrunk back would close them too, but
/// would round off every inside corner of the ink with them.)
///
/// Where the gaps are: grown by half the gap, the ink leaves the plane in
/// cores, each the middle of an area it will enclose once its gaps are
/// closed. Each core grown back by as much is that area, less its
/// corners. Where two of those meet, or where what's between them and the
/// ink touches the ink at two stretches (two lines that don't quite meet
/// at a corner), there's a gap; what touches it at one (the two edges
/// either side of a corner) is a corner, and is left open.
fn bridges(ink: &[Polyline], gap: f64, stop: Stop) -> Vec<Polyline> {
    if gap <= 0.0 {
        return Vec::new();
    }
    // (A little over half: the arcs are flattened inside the true circle,
    // and a gap just the width set should close.)
    let half = gap / 2.0 + 1.0;
    let grown = boolean::offset_round(ink, FillRule::EvenOdd, half);
    let (lo, hi) = extent(&grown);
    let frame = vec![vec![
        P::new(lo.x - MARGIN, lo.y - MARGIN),
        P::new(hi.x + MARGIN, lo.y - MARGIN),
        P::new(hi.x + MARGIN, hi.y + MARGIN),
        P::new(lo.x - MARGIN, hi.y + MARGIN),
    ]];
    let free = boolean::difference(&frame, FillRule::EvenOdd, ink);
    let (ink_cuts, free_cuts) = (Cuts::new(ink), Cuts::new(&free));
    let areas: Vec<Vec<Polyline>> = boolean::parts(
        &boolean::difference(&frame, FillRule::EvenOdd, &grown),
        FillRule::EvenOdd,
    )
    .into_iter()
    .map_while(|core| {
        if stop() {
            return None;
        }
        let back = boolean::offset_round(&core, FillRule::EvenOdd, half);
        let (a, b) = extent(&back);
        Some(op(&back, &free_cuts.within(a, b), PathOp::Intersect))
    })
    .filter(|a| !a.is_empty())
    .collect();
    let mut out = Vec::new();
    // Where two areas meet.
    let wide: Vec<Vec<Polyline>> = areas
        .iter()
        .map(|a| boolean::offset(a, FillRule::EvenOdd, TOUCH))
        .collect();
    let boxes: Vec<(P, P)> = wide.iter().map(|a| extent(a)).collect();
    let cuts: Vec<Cuts> = wide.iter().map(|a| Cuts::new(a)).collect();
    for i in 0..wide.len() {
        for j in i + 1..wide.len() {
            if !meet(boxes[i], boxes[j]) {
                continue;
            }
            if stop() {
                return Vec::new();
            }
            // (Where both are: one's often the outside, all the way round.)
            let ((a, b), (c, d)) = (boxes[i], boxes[j]);
            let (lo, hi) = (P::new(a.x.max(c.x), a.y.max(c.y)), P::new(b.x.min(d.x), b.y.min(d.y)));
            let both = op(&cuts[i].within(lo, hi), &cuts[j].within(lo, hi), PathOp::Intersect);
            for zone in boolean::parts(&both, FillRule::EvenOdd) {
                out.extend(bridges_round(&zone, &ink_cuts, half + 2.0, gap));
            }
        }
    }
    // What's between the areas and the ink.
    let all = boolean::union_normalized(&areas);
    let left = boolean::difference(&free, FillRule::EvenOdd, &all);
    for zone in boolean::parts(&left, FillRule::EvenOdd) {
        if area_of(&zone) <= 0.5 {
            continue;
        }
        if stop() {
            return Vec::new();
        }
        out.extend(bridges_round(&zone, &ink_cuts, TOUCH, gap));
    }
    out
}

/// The areas the ink `inks` (each an area's rings, even-odd) encloses,
/// with gaps under `gap` units closed (see [`bridges`]): each one's
/// outline, then its holes. It gives up, with none, once `stop` says to.
pub fn enclosed(inks: &[Vec<Polyline>], gap: f64, stop: Stop) -> Vec<Vec<Polyline>> {
    let ink = boolean::union_normalized(inks);
    if ink.is_empty() || stop() {
        return Vec::new();
    }
    let bridged = bridges(&ink, gap, stop);
    if stop() {
        return Vec::new();
    }
    let closed = if bridged.is_empty() {
        ink
    } else {
        // (Nonzero: where two bridges cross is bridged too.)
        boolean::union_normalized(&[ink, boolean::normalize(&bridged, FillRule::NonZero)])
    };
    if stop() {
        return Vec::new();
    }
    let (lo, hi) = extent(&closed);
    let (lo, hi) = (
        P::new(lo.x - MARGIN, lo.y - MARGIN),
        P::new(hi.x + MARGIN, hi.y + MARGIN),
    );
    let frame = vec![vec![
        P::new(lo.x, lo.y),
        P::new(hi.x, lo.y),
        P::new(hi.x, hi.y),
        P::new(lo.x, hi.y),
    ]];
    let outside = boolean::difference(&frame, FillRule::EvenOdd, &closed);
    if stop() {
        return Vec::new();
    }
    boolean::parts(&outside, FillRule::EvenOdd)
        .into_iter()
        // (The part that reaches the frame is the outside of it all.)
        .filter(|part| {
            let (a, b) = extent(part);
            a.x > lo.x + 1.0 && a.y > lo.y + 1.0 && b.x < hi.x - 1.0 && b.y < hi.y - 1.0
        })
        .filter(|part| !slight(part))
        .collect()
}

/// Which of `areas` `p` is in.
pub fn area_at(areas: &[Vec<Polyline>], p: P) -> Option<usize> {
    areas
        .iter()
        .position(|a| point_inside(a, FillRule::EvenOdd, p))
}

/// The box an object's ink is in.
fn box_of(g: &crate::svg::Geometry) -> Bounds {
    let mut b = Bounds::empty();
    match g {
        crate::svg::Geometry::Fill { rings, .. } => rings.iter().flatten().for_each(|&p| b.add(p)),
        crate::svg::Geometry::Stroke { lines, width } => {
            let half = width.max(1.0) / 2.0;
            for &p in lines.iter().flat_map(|(l, _)| l) {
                b.add(P::new(p.x - half, p.y - half));
                b.add(P::new(p.x + half, p.y + half));
            }
        }
    }
    b
}

impl Document {
    /// Object `i`'s ink: its area, a line's with round ends.
    pub fn bucket_ink(&self, i: usize) -> Vec<Polyline> {
        match &self.shapes[i].geometry {
            // A line's ink is round at its ends, as the thread lies:
            // two lines drawn to meet at a corner then meet, where a
            // square end would leave a notch beside the other line.
            crate::svg::Geometry::Stroke { lines, width } => {
                let w = width.max(1.0);
                let all: Vec<(Vec<Polyline>, FillRule)> = lines
                    .iter()
                    .map(|(l, closed)| {
                        let mut l = l.clone();
                        if *closed && let Some(&first) = l.first() {
                            l.push(first);
                        }
                        (boolean::brush_area(&l, w), FillRule::NonZero)
                    })
                    .collect();
                boolean::union(&all)
            }
            _ => self.clean_area(i),
        }
    }

    /// The ink of objects `among` (see the module's notes): each one's
    /// area, even-odd, design units.
    pub fn bucket_inks(&self, among: &[usize]) -> Vec<Vec<Polyline>> {
        among
            .iter()
            .filter(|&&i| i < self.shapes.len())
            .map(|&i| self.bucket_ink(i))
            .filter(|a| !a.is_empty())
            .collect()
    }

    /// What's on top at `p` of the objects `among`: the ground the Paint
    /// Bucket pours onto there, none where the fabric shows.
    pub fn bucket_ground(&self, among: &[usize], p: P) -> Option<usize> {
        among.iter().copied().rev().find(|&i| {
            self.shapes.get(i).is_some_and(|s| match &s.geometry {
                crate::svg::Geometry::Fill { rings, rule } => point_inside(rings, *rule, p),
                crate::svg::Geometry::Stroke { lines, width } => {
                    let half = width.max(1.0) / 2.0;
                    lines.iter().any(|(l, closed)| {
                        let back = (*closed && l.len() > 1).then(|| [l[l.len() - 1], l[0]]);
                        l.windows(2).chain(back.as_ref().map(|b| &b[..])).any(|w| {
                            let d = w[1] - w[0];
                            let l2 = d.dot(d);
                            let t = if l2 > 0.0 { ((p - w[0]).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                            (w[0] + d * t).dist(p) <= half
                        })
                    })
                }
            })
        })
    }

    /// The areas that those of the objects `among` sewn over `ground`
    /// enclose, gaps under `gap` units closed (see [`enclosed`]).
    pub fn bucket_areas(&self, among: &[usize], ground: Option<usize>, gap: f64, stop: Stop) -> Vec<Vec<Polyline>> {
        let over: Vec<usize> = among.iter().copied().filter(|&i| ground.is_none_or(|g| i > g)).collect();
        // (Each object's ink is a path operation or two: a search told to
        // stop doesn't work the rest out.)
        let inks: Vec<Vec<Polyline>> = over
            .iter()
            .filter(|&&i| i < self.shapes.len())
            .map_while(|&i| (!stop()).then(|| self.bucket_ink(i)))
            .filter(|a| !a.is_empty())
            .collect();
        if stop() {
            return Vec::new();
        }
        enclosed(&inks, gap, stop)
    }

    /// Which of `areas` the bucket fills at `p`, where `ground` is. None
    /// of an area whose ground stops inside it: that's a patch in it, or
    /// its fill, and what's poured would cover it.
    pub fn bucket_area_at(&self, areas: &[Vec<Polyline>], ground: Option<usize>, p: P) -> Option<usize> {
        let k = area_at(areas, p)?;
        let past = ground.is_none_or(|g| {
            let (a, b) = extent(&areas[k]);
            let ground = box_of(&self.shapes[g].geometry);
            ground.min.x < a.x - INSIDE
                || ground.min.y < a.y - INSIDE
                || ground.max.x > b.x + INSIDE
                || ground.max.y > b.y + INSIDE
        });
        past.then_some(k)
    }

    /// The Paint Bucket: a new filled shape, in thread `color`, of the
    /// area that the objects `among` enclose at `at` (design units), gaps
    /// under `gap` units closed, grown by `overlap` units so its edge runs
    /// under what's round it rather than leave the fabric showing between.
    /// Returns its index.
    pub fn paint_bucket(
        &mut self,
        among: &[usize],
        at: P,
        gap: f64,
        overlap: f64,
        color: [u8; 3],
    ) -> Result<usize> {
        let ground = self.bucket_ground(among, at);
        let areas = self.bucket_areas(among, ground, gap, &|| false);
        let Some(k) = self.bucket_area_at(&areas, ground, at) else {
            bail!("nothing encloses that spot");
        };
        self.pour(&areas[k], among, ground, gap, overlap, color)
    }

    /// [`Self::paint_bucket`] with the `area` found already.
    /// It's sewn after `ground`, just before the first of the objects over
    /// that which are round it, so they are sewn over its edge.
    pub fn pour(
        &mut self,
        area: &[Polyline],
        among: &[usize],
        ground: Option<usize>,
        gap: f64,
        overlap: f64,
        color: [u8; 3],
    ) -> Result<usize> {
        let uids: Vec<usize> = among
            .iter()
            .filter(|&&i| ground.is_none_or(|g| i > g))
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.sync()?;
        let among = self.uid_indices(&uids);
        // The objects round it: those whose ink the area, grown a little
        // past the closing of the gaps, runs into.
        let reach = boolean::offset_round(area, FillRule::EvenOdd, gap / 2.0 + 3.0);
        let reach_box = extent(&reach);
        // (The first of them: `among` is in sewing order, and the rest
        // needn't be looked at. Each look is a path operation, and a design
        // has hundreds.)
        debug_assert!(among.is_sorted());
        let first_round = among.iter().copied().find(|&i| {
            let b = box_of(&self.shapes[i].geometry);
            meet((b.min, b.max), reach_box)
                && !parts_kept(&op(&self.bucket_ink(i), &reach, PathOp::Intersect)).is_empty()
        });
        let grown = if overlap > 0.0 {
            boolean::offset_round(area, FillRule::EvenOdd, overlap)
        } else {
            area.to_vec()
        };
        if area_of(&grown) <= 0.0 {
            bail!("nothing encloses that spot");
        }
        let path = fit(&grown, &[]);
        if path.is_empty() {
            bail!("nothing encloses that spot");
        }
        let params = Params {
            kind: Some(Kind::Fill),
            ..Default::default()
        };
        match first_round {
            Some(beside) => {
                let made = vec![Made {
                    path,
                    beside,
                    color,
                    params,
                    name: "fill".into(),
                    // (At the top of the document, by the group the
                    // object round it is in: not inside that group,
                    // which may be a live trace, made again from its
                    // picture.)
                    keep: Some(0),
                    line: None,
                }];
                self.insert_made(made, &[])?
                    .first()
                    .copied()
                    .ok_or_else(|| anyhow::anyhow!("the filled area has no size"))
            }
            None => self.add_drawing_path(&path, color, Kind::Fill),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, w: f64) -> Polyline {
        vec![
            P::new(x, y),
            P::new(x + w, y),
            P::new(x + w, y + w),
            P::new(x, y + w),
        ]
    }

    /// A ring of ink: a square `w` across, with a square hole `t` in from
    /// its edge.
    fn ring(x: f64, y: f64, w: f64, t: f64) -> Vec<Polyline> {
        let mut hole = square(x + t, y + t, w - 2.0 * t);
        hole.reverse();
        boolean::normalize(&[square(x, y, w), hole], FillRule::EvenOdd)
    }

    #[test]
    fn a_ring_encloses_its_hole_and_nothing_outside() {
        let areas = enclosed(&[ring(0.0, 0.0, 200.0, 20.0)], 0.0, &|| false);
        assert_eq!(areas.len(), 1);
        let a = area_of(&areas[0]);
        assert!((a - 160.0 * 160.0).abs() < 50.0, "{a}");
        assert!(area_at(&areas, P::new(100.0, 100.0)).is_some());
        assert!(area_at(&areas, P::new(10.0, 10.0)).is_none(), "on the ink");
        assert!(area_at(&areas, P::new(-50.0, 100.0)).is_none(), "outside");
    }

    #[test]
    fn what_lies_inside_is_left_out_of_the_area() {
        // An eye in the face: the area has a hole there.
        let eye = boolean::normalize(&[square(90.0, 90.0, 20.0)], FillRule::EvenOdd);
        let areas = enclosed(&[ring(0.0, 0.0, 200.0, 20.0), eye], 0.0, &|| false);
        let k = area_at(&areas, P::new(50.0, 50.0)).expect("the face");
        assert!(!point_inside(&areas[k], FillRule::EvenOdd, P::new(100.0, 100.0)));
        let a = area_of(&areas[k]);
        assert!((a - (160.0 * 160.0 - 400.0)).abs() < 50.0, "{a}");
    }

    #[test]
    fn a_gap_narrower_than_the_closing_is_closed() {
        // The ring with a 2-unit break in its right side.
        let broken = boolean::difference(
            &ring(0.0, 0.0, 200.0, 20.0),
            FillRule::EvenOdd,
            &[vec![
                P::new(170.0, 99.0),
                P::new(210.0, 99.0),
                P::new(210.0, 101.0),
                P::new(170.0, 101.0),
            ]],
        );
        assert!(enclosed(std::slice::from_ref(&broken), 0.0, &|| false).is_empty(), "leaks");
        let areas = enclosed(&[broken], 5.0, &|| false);
        assert_eq!(areas.len(), 1);
        // Grown back to the ink, near enough.
        let a = area_of(&areas[0]);
        assert!((a - 160.0 * 160.0).abs() < 400.0, "{a}");
    }

    #[test]
    fn closing_gaps_leaves_the_corners_sharp() {
        // A triangle's outline, a band 20 units wide; inside it a
        // triangle with corners far sharper than the gap closed.
        let tri = |k: f64| {
            vec![P::new(0.0 + k, 0.0 + k * 0.5), P::new(600.0 - k * 3.2, 0.0 + k * 0.5), P::new(0.0 + k, 300.0 - k * 1.6)]
        };
        let mut inner = tri(20.0);
        inner.reverse();
        let ink = boolean::normalize(&[tri(0.0), inner.clone()], FillRule::EvenOdd);
        let open = enclosed(std::slice::from_ref(&ink), 0.0, &|| false);
        let shut = enclosed(&[ink], 10.0, &|| false);
        assert_eq!(open.len(), 1);
        assert_eq!(shut.len(), 1);
        let (a, b) = (area_of(&open[0]), area_of(&shut[0]));
        assert!((a - b).abs() < 2.0, "{a} {b}");
        // Right into the sharpest corner.
        let tip = inner[1];
        let (lo, hi) = extent(&shut[0]);
        assert!(hi.x > tip.x - 2.0, "{hi:?} for {tip:?} ({lo:?})");
    }

    #[test]
    fn lines_that_nearly_meet_close_at_the_gap_and_keep_their_corner() {
        // Three lines round a triangle, 5 units wide: open 20 units at the
        // top, and at the bottom right the bottom line stops 3 units short
        // of the right one (whose middle is at x = 55.45 there).
        let line = |a: P, b: P| boolean::brush_area(&[a, b], 5.0);
        let inks = vec![
            line(P::new(-12.5, 0.0), P::new(-100.0, 300.0)),
            line(P::new(12.5, 0.0), P::new(60.0, 330.0)),
            line(P::new(-100.0, 300.0), P::new(47.45, 300.0)),
        ];
        assert!(enclosed(&inks, 0.0, &|| false).is_empty(), "leaks");
        assert!(enclosed(&inks, 16.0, &|| false).is_empty(), "a 2 mm gap shouldn't close at 1.6");
        let areas = enclosed(&inks, 20.0, &|| false);
        assert_eq!(areas.len(), 1, "a 2 mm gap closes at 2 mm");
        // Right into the bottom right corner: not rounded off.
        let k = area_at(&areas, P::new(0.0, 200.0)).unwrap();
        assert!(point_inside(&areas[k], FillRule::EvenOdd, P::new(50.0, 296.0)));
        // Nor the top left one, where two lines do meet.
        assert!(point_inside(&areas[k], FillRule::EvenOdd, P::new(-92.0, 296.0)));
    }


    /// A line's ink: a band `w` wide from `a` to `b`, butt ends.
    fn band(a: P, b: P, w: f64) -> Vec<Polyline> {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / l * w / 2.0, dx / l * w / 2.0);
        boolean::normalize(
            &[vec![
                P::new(a.x + nx, a.y + ny),
                P::new(b.x + nx, b.y + ny),
                P::new(b.x - nx, b.y - ny),
                P::new(a.x - nx, a.y - ny),
            ]],
            FillRule::EvenOdd,
        )
    }

    #[test]
    fn three_lines_with_a_gap_as_wide_as_the_setting_fill_to_their_corners() {
        // As drawn: three lines round a long, thin triangle, open at the
        // top by 20 units (2 mm) between their ends, the two at the
        // bottom right crossing at a sharp corner.
        let w = 3.5;
        let left = band(P::new(-42.0, -40.0), P::new(-90.0, 140.0), w);
        let right = band(P::new(-20.0, -40.0), P::new(30.0, 185.0), w);
        let bottom = band(P::new(-92.0, 138.0), P::new(33.0, 188.0), w);
        let inks = [left, right, bottom];
        assert!(enclosed(&inks, 0.0, &|| false).is_empty(), "leaks at the top");
        // The ends' inner edges are 22 - 3.5 units apart, near enough.
        let areas = enclosed(&inks, 20.0, &|| false);
        assert_eq!(areas.len(), 1, "closed by a setting of 2 mm");
        let fill = &areas[0];
        // Into the sharp bottom-right corner, right to its tip...
        let tip = P::new(23.0, 180.0);
        assert!(point_inside(fill, FillRule::EvenOdd, tip), "the corner's tip");
        // ...the bottom-left one...
        assert!(point_inside(fill, FillRule::EvenOdd, P::new(-80.0, 134.0)));
        // ...and up to the gap, not stopping short where the lines are
        // still a gap apart.
        let (a, _) = extent(fill);
        assert!(a.y < -30.0, "the top: {a:?}");
    }


    #[test]
    fn a_gap_between_two_enclosed_areas_keeps_them_apart() {
        // Two rooms in one ring, the wall between them with a 10-unit
        // door: closing 2 mm gaps, they're two areas, not one.
        let wall = |y0: f64, y1: f64| boolean::normalize(&[square(-10.0, 0.0, 20.0).into_iter().map(|p| P::new(p.x, if p.y > 0.0 { y1 } else { y0 })).collect()], FillRule::EvenOdd);
        let inks = vec![ring(-200.0, 0.0, 400.0, 20.0), wall(10.0, 195.0), wall(205.0, 390.0)];
        assert_eq!(enclosed(&inks, 0.0, &|| false).len(), 1, "one room through the door");
        assert_eq!(enclosed(&inks, 20.0, &|| false).len(), 2);
    }

    #[test]
    fn the_bucket_makes_a_fill_sewn_before_the_outline_round_it() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40">
            <path id="head" d="M0 0H30V30H0Z M3 3V27H27V3Z" fill="#202020" fill-rule="evenodd"/>
            <circle id="eye" cx="10" cy="10" r="2" fill="#202020"/>
        </svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let among: Vec<usize> = (0..d.shapes.len()).collect();
        // (The design is centred on the hoop: the head runs from -150 to
        // 150 units, its inside from -120 to 120, the eye round -50, -50.)
        let at = P::new(50.0, 50.0);
        let n = d.shapes.len();
        let i = d
            .paint_bucket(&among, at, 5.0, 3.0, [200, 100, 0])
            .unwrap();
        assert_eq!(d.shapes.len(), n + 1);
        let s = &d.shapes[i];
        assert_eq!(s.color, [200, 100, 0]);
        assert_eq!(s.params.kind, Some(Kind::Fill));
        // Sewn first: before the head round it.
        assert_eq!(i, 0, "{:?}", d.shapes.iter().map(|s| &s.id).collect::<Vec<_>>());
        let (rings, rule) = d.area(i);
        assert!(point_inside(&rings, rule, at));
        // The eye is a hole in it; the fill runs 0.3 mm under the head.
        assert!(!point_inside(&rings, rule, P::new(-50.0, -50.0)));
        assert!(point_inside(&rings, rule, P::new(-121.5, 0.0)));
        assert!(!point_inside(&rings, rule, P::new(-135.0, 0.0)));
        // Outside, or on the ink: nothing.
        assert!(d.paint_bucket(&among, P::new(180.0, 180.0), 5.0, 3.0, [0; 3]).is_err());
    }

    /// A face's outline on a background, before it in the sequence: the
    /// background is what's poured onto, sewn or not, and the new fill
    /// goes between the two. Once it's there, it isn't filled again.
    #[test]
    fn an_outline_on_a_background_is_filled_over_it() {
        for background in ["bg", "bg skip", "bg running"] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="-5 -5 40 40">
                <rect id="{background}" x="-5" y="-5" width="40" height="40" fill="#eeeeee"/>
                <circle id="cheek" cx="20" cy="20" r="2" fill="#ff8080"/>
                <path id="head" d="M0 0H30V30H0Z M3 3V27H27V3Z" fill="#202020" fill-rule="evenodd"/></svg>"##
            );
            let mut d = Document::from_svg(&svg, "t", None).unwrap();
            let sewn = |d: &Document| -> Vec<usize> {
                (0..d.shapes.len()).filter(|&i| d.shapes[i].params.kind != Some(Kind::Skip)).collect()
            };
            let at = P::new(-50.0, -50.0);
            let among = sewn(&d);
            let i = d.paint_bucket(&among, at, 5.0, 3.0, [200, 100, 0]).unwrap();
            assert!(d.shapes[0].id.starts_with("bg") && i == 1, "{background}: {i}");
            let (rings, rule) = d.area(i);
            assert!(point_inside(&rings, rule, at));
            assert!(!point_inside(&rings, rule, P::new(50.0, 50.0)), "the cheek is left out of it");
            let among = sewn(&d);
            assert!(d.paint_bucket(&among, at, 5.0, 3.0, [0; 3]).is_err(), "{background}: filled already");
            // On the cheek, the outline, or the background outside it.
            for p in [P::new(50.0, 50.0), P::new(-135.0, 0.0), P::new(-170.0, 0.0)] {
                assert!(d.paint_bucket(&among, p, 5.0, 3.0, [0; 3]).is_err(), "{background} {p:?}");
            }
        }
    }

    /// Four blocks with narrow ways between them: each way is closed at its
    /// mouth, so all of the cross between them is filled.
    #[test]
    fn a_way_between_two_blocks_is_closed_at_its_mouth() {
        let block = |x: f64, y: f64| vec![vec![P::new(x, y), P::new(x + 200.0, y), P::new(x + 200.0, y + 100.0), P::new(x, y + 100.0)]];
        let areas = enclosed(&[block(0.0, 0.0), block(225.0, 0.0), block(0.0, 125.0), block(225.0, 125.0)], 30.0, &|| false);
        assert_eq!(areas.len(), 1);
        let whole = 425.0 * 25.0 + 200.0 * 25.0;
        assert!(area_of(&areas[0]) > 0.97 * whole, "{} of {whole}", area_of(&areas[0]));
    }

    /// Two blocks over a bar: the bridges from one to the other and from
    /// each down to the bar cross at the blocks' corners, and still hold.
    #[test]
    fn bridges_that_cross_leave_no_way_out() {
        let block = |x: f64, y: f64, w: f64| vec![vec![P::new(x, y), P::new(x + w, y), P::new(x + w, y + 20.0), P::new(x, y + 20.0)]];
        let areas = enclosed(&[block(0.0, 0.0, 100.0), block(125.0, 0.0, 100.0), block(-60.0, 70.0, 340.0)], 55.0, &|| false);
        assert!(areas.iter().any(|a| area_of(a) > 4000.0), "{:?}", areas.iter().map(|a| area_of(a)).collect::<Vec<_>>());
    }

    #[test]
    fn a_cut_is_the_same_as_one_from_all_of_it() {
        let ink = ring(0.0, 0.0, 900.0, 40.0);
        let cuts = Cuts::new(&ink);
        for k in 0..60 {
            let (x, y) = (k as f64 * 37.0 % 900.0 - 20.0, k as f64 * 91.0 % 900.0 - 20.0);
            let (lo, hi) = (P::new(x, y), P::new(x + 10.0 + k as f64 * 3.0, y + 30.0 + k as f64));
            let (a, b) = (cuts.within(lo, hi), boolean::clip_normalized_to_rect(&ink, lo, hi));
            let area = |r: &[Polyline]| r.iter().map(|r| boolean::ring_area(r)).sum::<f64>();
            assert!((area(&a) - area(&b)).abs() < 0.5, "{lo:?} {hi:?}: {} {}", area(&a), area(&b));
        }
    }
}
