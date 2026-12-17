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

/// What closes the gaps under `gap` units in `ink` (clean rings): the
/// pieces a closing (grow by half the gap, shrink back) adds that bridge a
/// gap, touching the ink on two sides or more. The closing also fills in
/// every inside corner of the ink, and a fill made of what's left would
/// have its corners rounded off: those pieces touch the ink at one
/// stretch only (the two edges either side of the corner), and are left.
fn bridges(ink: &[Polyline], gap: f64) -> Vec<Polyline> {
    let half = gap / 2.0;
    if half <= 0.0 {
        return Vec::new();
    }
    let grown = boolean::offset_round(ink, FillRule::EvenOdd, half);
    let closing = boolean::offset_round(&grown, FillRule::EvenOdd, -half);
    let added = boolean::difference(&closing, FillRule::EvenOdd, ink);
    // How near a piece's edge the ink is taken to touch it (units).
    const TOUCH: f64 = 0.5;
    boolean::parts(&added, FillRule::EvenOdd)
        .into_iter()
        .filter(|piece| area_of(piece) > 0.5)
        .filter(|piece| {
            let (a, b) = extent(piece);
            let pad = TOUCH + 1.0;
            let near = boolean::clip_normalized_to_rect(
                ink,
                P::new(a.x - pad, a.y - pad),
                P::new(b.x + pad, b.y + pad),
            );
            let band = boolean::offset(piece, FillRule::EvenOdd, TOUCH);
            let contacts = boolean::parts(
                &op(&band, &near, PathOp::Intersect),
                FillRule::EvenOdd,
            )
            .into_iter()
            .filter(|c| area_of(c) > 0.05)
            .count();
            contacts >= 2
        })
        .flatten()
        .collect()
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
    /// The ink of objects `among` (see the module's notes): each one's
    /// area, even-odd, design units.
    pub fn bucket_inks(&self, among: &[usize]) -> Vec<Vec<Polyline>> {
        among
            .iter()
            .filter(|&&i| i < self.shapes.len())
            .map(|&i| self.clean_area(i))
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
                let ink = self.clean_area(i);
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
