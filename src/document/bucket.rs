//! The Paint Bucket: a new filled shape of an area that other objects
//! enclose, found as Photoshop's bucket finds what it pours into. A
//! traced outline is a shape in its own right (a ring of satin, say), and
//! what it runs round (a face, inside a head) is no shape at all, only the
//! fabric showing through: here it becomes one, to give a fill or a
//! couching of its own.
//!
//! Every object that shows is ink: a fill its area, a line the band its
//! stroke covers. What's enclosed is each part of the plane outside all
//! the ink that doesn't reach out past it. Gaps narrower than a set width
//! are bridged first, so a hairline break in a traced outline doesn't let
//! the paint out; the area's corners are left as sharp as the ink's.

use super::Document;
use super::build::{Made, area_of, extent, fit, meet, op, parts_kept, slight};
use crate::boolean::{self, PathOp};
use crate::geom::{FillRule, P, Polyline, point_inside};
use crate::params::{Kind, Params};
use anyhow::{Result, bail};

/// How far outside the ink the frame round it lies (units): what's
/// between the two is the outside, which the bucket doesn't pour into.
const MARGIN: f64 = 20.0;

/// The nearest points of two areas' outlines (units): one on each.
fn nearest(a: &[Polyline], b: &[Polyline]) -> Option<(P, P)> {
    let mut best: Option<(f64, P, P)> = None;
    let mut from = |x: &[Polyline], y: &[Polyline], flip: bool| {
        for &p in x.iter().flatten() {
            for r in y {
                for k in 0..r.len() {
                    let (s, e) = (r[k], r[(k + 1) % r.len()]);
                    let se = e - s;
                    let l2 = se.dot(se);
                    let t = if l2 > 0.0 { ((p - s).dot(se) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let q = s + se * t;
                    let d = p.dist(q);
                    if best.is_none_or(|b| d < b.0) {
                        best = Some(if flip { (d, q, p) } else { (d, p, q) });
                    }
                }
            }
        }
    };
    from(a, b, false);
    from(b, a, true);
    best.map(|(_, p, q)| (p, q))
}

/// How near the ink is taken to touch an area (units).
const TOUCH: f64 = 0.5;

/// How wide a bridge across a gap is (units).
const BRIDGE: f64 = 2.0;

/// The bridges across the gaps (under `gap` units) that the ink round
/// `zone` leaves, ink within `reach` of it: a thin straight line across
/// from one side to the other where they come nearest, for each two
/// stretches of ink round it.
fn bridges_round(zone: &[Polyline], ink: &[Polyline], reach: f64, gap: f64) -> Vec<Polyline> {
    let (a, b) = extent(zone);
    let pad = reach + 1.0;
    let near = boolean::clip_normalized_to_rect(
        ink,
        P::new(a.x - pad, a.y - pad),
        P::new(b.x + pad, b.y + pad),
    );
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
            let Some((p, q)) = nearest(&sides[i], &sides[j]) else {
                continue;
            };
            if p.dist(q) > gap + 2.0 {
                continue;
            }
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
fn bridges(ink: &[Polyline], gap: f64) -> Vec<Polyline> {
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
    let areas: Vec<Vec<Polyline>> = boolean::parts(
        &boolean::difference(&frame, FillRule::EvenOdd, &grown),
        FillRule::EvenOdd,
    )
    .into_iter()
    .map(|core| op(&boolean::offset_round(&core, FillRule::EvenOdd, half), &free, PathOp::Intersect))
    .filter(|a| !a.is_empty())
    .collect();
    let mut out = Vec::new();
    // Where two areas meet.
    let wide: Vec<Vec<Polyline>> = areas
        .iter()
        .map(|a| boolean::offset(a, FillRule::EvenOdd, TOUCH))
        .collect();
    let boxes: Vec<(P, P)> = wide.iter().map(|a| extent(a)).collect();
    for i in 0..wide.len() {
        for j in i + 1..wide.len() {
            if !meet(boxes[i], boxes[j]) {
                continue;
            }
            for zone in boolean::parts(&op(&wide[i], &wide[j], PathOp::Intersect), FillRule::EvenOdd) {
                out.extend(bridges_round(&zone, ink, half + 2.0, gap));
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
        out.extend(bridges_round(&zone, ink, TOUCH, gap));
    }
    out
}

/// The areas the ink `inks` (each an area's rings, even-odd) encloses,
/// with gaps under `gap` units closed (see [`bridges`]): each one's
/// outline, then its holes.
pub fn enclosed(inks: &[Vec<Polyline>], gap: f64) -> Vec<Vec<Polyline>> {
    let ink = boolean::union_normalized(inks);
    if ink.is_empty() {
        return Vec::new();
    }
    let bridged = bridges(&ink, gap);
    let closed = if bridged.is_empty() {
        ink
    } else {
        boolean::union_normalized(&[ink, boolean::normalize(&bridged, FillRule::EvenOdd)])
    };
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

    /// The areas the objects `among` enclose, gaps under `gap` units
    /// closed (see [`enclosed`]).
    pub fn bucket_areas(&self, among: &[usize], gap: f64) -> Vec<Vec<Polyline>> {
        enclosed(&self.bucket_inks(among), gap)
    }

    /// The Paint Bucket: a new filled shape, in thread `color`, of the
    /// area that the objects `among` enclose at `at` (design units), gaps
    /// under `gap` units closed, grown by `overlap` units so its edge runs
    /// under what's round it rather than leave the fabric showing between.
    /// It's sewn just before the first of the objects round it, so they
    /// are sewn over its edge. Returns its index.
    pub fn paint_bucket(
        &mut self,
        among: &[usize],
        at: P,
        gap: f64,
        overlap: f64,
        color: [u8; 3],
    ) -> Result<usize> {
        let uids: Vec<usize> = among
            .iter()
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.sync()?;
        let among = self.uid_indices(&uids);
        let areas = self.bucket_areas(&among, gap);
        let Some(k) = area_at(&areas, at) else {
            bail!("nothing encloses that spot");
        };
        let area = &areas[k];
        // The objects round it: those whose ink the area, grown a little
        // past the closing of the gaps, runs into.
        let reach = boolean::offset_round(area, FillRule::EvenOdd, gap / 2.0 + 3.0);
        let reach_box = extent(&reach);
        let first_round = among
            .iter()
            .copied()
            .filter(|&i| {
                let ink = self.bucket_ink(i);
                !ink.is_empty()
                    && meet(extent(&ink), reach_box)
                    && !parts_kept(&op(&ink, &reach, PathOp::Intersect)).is_empty()
            })
            .min();
        let grown = if overlap > 0.0 {
            boolean::offset_round(area, FillRule::EvenOdd, overlap)
        } else {
            area.clone()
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
        let areas = enclosed(&[ring(0.0, 0.0, 200.0, 20.0)], 0.0);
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
        let areas = enclosed(&[ring(0.0, 0.0, 200.0, 20.0), eye], 0.0);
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
        assert!(enclosed(std::slice::from_ref(&broken), 0.0).is_empty(), "leaks");
        let areas = enclosed(&[broken], 5.0);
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
        let open = enclosed(std::slice::from_ref(&ink), 0.0);
        let shut = enclosed(&[ink], 10.0);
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
        assert!(enclosed(&inks, 0.0).is_empty(), "leaks");
        assert!(enclosed(&inks, 16.0).is_empty(), "a 2 mm gap shouldn't close at 1.6");
        let areas = enclosed(&inks, 20.0);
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
        assert!(enclosed(&inks, 0.0).is_empty(), "leaks at the top");
        // The ends' inner edges are 22 - 3.5 units apart, near enough.
        let areas = enclosed(&inks, 20.0);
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
        assert_eq!(enclosed(&inks, 0.0).len(), 1, "one room through the door");
        assert_eq!(enclosed(&inks, 20.0).len(), 2);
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
}
