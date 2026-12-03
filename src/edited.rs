//! Stitches edited by hand: an object's needle points as someone moved,
//! added and took them out one by one, kept with the object instead of the
//! stitches its outline and settings would be given.
//!
//! The object is still what it was (a fill, a satin, a line): its outline
//! and its settings are kept, and its stitches can be made from them again
//! (the edits are then gone, as in Wilcom's Stitch Edit). Until then the
//! planner sews the points here, in their order, and nothing else about the
//! design changes them.
//!
//! They're kept from the object's own origin (see [`crate::svg::Shape::origin`]),
//! so they move with it, and in the SVG as an attribute of its element
//! ([`ATTR`], [`STROKE_ATTR`] for the outline of an element that's filled
//! too): runs of needle points, each point `X,Y` in hundredths of a
//! millimetre, points apart by a space and runs by `;`. Between two runs
//! the thread gets there as it does between any two pieces of stitching.
//! A `u` or a `t` among the points says the ones after it are underlay,
//! or thread carried under the object from one part of it to the next,
//! and an `s` that they're the stitching that shows again (as a run's
//! are to begin with): see [`Layer`].

use crate::geom::{P, Polyline};
use std::sync::Arc;

/// The attribute an element's edited stitches are kept in.
pub const ATTR: &str = "data-zigzag-stitches";
/// The same for the outline (stroke) of an element that's filled too.
pub const STROKE_ATTR: &str = "data-zigzag-stroke-stitches";

/// More needle points than any machine takes.
pub const MAX_POINTS: usize = 2_000_000;
/// Further from the object's origin than any hoop reaches (hundredths of
/// a millimetre: 10 m).
const MAX_COORD: i64 = 1_000_000;

/// What a needle point is of: the stitching that shows, the underlay
/// sewn first beneath it, or the thread carried under it from one part
/// of the object to another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Layer {
    #[default]
    Top,
    Underlay,
    Travel,
}

impl Layer {
    /// As it's written among the points: before the first point of a
    /// stretch that isn't of the layer the one before it was (a run
    /// begins as top stitching).
    fn word(self) -> &'static str {
        match self {
            Layer::Top => "s",
            Layer::Underlay => "u",
            Layer::Travel => "t",
        }
    }

    fn of(word: &str) -> Option<Layer> {
        match word {
            "s" => Some(Layer::Top),
            "u" => Some(Layer::Underlay),
            "t" => Some(Layer::Travel),
            _ => None,
        }
    }
}

/// An object's stitches as edited by hand.
#[derive(Clone)]
pub struct Stitches {
    /// Needle points, in the order they're sewn: units (0.1 mm) from the
    /// object's origin, each on the grid they're kept on (0.01 mm).
    runs: Vec<Polyline>,
    /// What each of them is of.
    layers: Vec<Vec<Layer>>,
    /// As they're written in the SVG.
    text: String,
    /// A fingerprint of them.
    key: u64,
}

impl std::fmt::Debug for Stitches {
    // (Short: a shape's Debug is part of what its planned stitches are
    // kept by.)
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Stitches({} points, {:016x})", self.count(), self.key)
    }
}

impl PartialEq for Stitches {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.text == other.text
    }
}

type Kept = Vec<Vec<(i64, i64, Layer)>>;

impl Stitches {
    /// Stitches from runs of needle points (units from the object's
    /// origin), all of them top stitching. A run of fewer than two points
    /// isn't one, nor is a point where the one before it is; None when
    /// nothing's left.
    pub fn new(runs: &[Polyline]) -> Option<Arc<Stitches>> {
        Self::marked(runs, &[])
    }

    /// The same, `layers` saying what each point is of (run by run, point
    /// by point; top stitching where it doesn't say).
    pub fn marked(runs: &[Polyline], layers: &[Vec<Layer>]) -> Option<Arc<Stitches>> {
        let grid = |v: f64| -> Option<i64> {
            let h = (v * 10.0).round();
            (h.is_finite() && h.abs() <= MAX_COORD as f64).then_some(h as i64)
        };
        let mut kept: Kept = Vec::new();
        let mut total = 0usize;
        for (k, run) in runs.iter().enumerate() {
            let of = layers.get(k);
            let mut pts: Vec<(i64, i64, Layer)> = Vec::with_capacity(run.len());
            for (j, q) in run.iter().enumerate() {
                let layer = of.and_then(|l| l.get(j)).copied().unwrap_or_default();
                let at = (grid(q.x)?, grid(q.y)?, layer);
                if pts.last().is_none_or(|l| (l.0, l.1) != (at.0, at.1)) {
                    pts.push(at);
                }
            }
            if pts.len() >= 2 {
                total += pts.len();
                kept.push(pts);
            }
        }
        if kept.is_empty() || total > MAX_POINTS {
            return None;
        }
        Some(Arc::new(Self::from_grid(kept)))
    }

    /// Stitches from needle points where they are in the design, for an
    /// object whose origin is `origin`.
    pub fn at_origin(runs: &[Polyline], origin: P) -> Option<Arc<Stitches>> {
        Self::marked_at_origin(runs, &[], origin)
    }

    /// The same, `layers` saying what each point is of.
    pub fn marked_at_origin(
        runs: &[Polyline],
        layers: &[Vec<Layer>],
        origin: P,
    ) -> Option<Arc<Stitches>> {
        let rel: Vec<Polyline> = runs
            .iter()
            .map(|r| r.iter().map(|&q| q - origin).collect())
            .collect();
        Self::marked(&rel, layers)
    }

    fn from_grid(kept: Kept) -> Stitches {
        let mut text = String::with_capacity(kept.iter().map(|r| r.len() * 12).sum());
        for (k, run) in kept.iter().enumerate() {
            if k > 0 {
                text.push(';');
            }
            let mut layer = Layer::Top;
            for (j, (x, y, of)) in run.iter().enumerate() {
                if j > 0 {
                    text.push(' ');
                }
                if *of != layer {
                    layer = *of;
                    text.push_str(layer.word());
                    text.push(' ');
                }
                use std::fmt::Write;
                let _ = write!(text, "{x},{y}");
            }
        }
        // (FNV-1a: the same from one run of the app to the next.)
        let mut key: u64 = 0xcbf29ce484222325;
        for b in text.bytes() {
            key = (key ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
        let runs = kept
            .iter()
            .map(|r| r.iter().map(|&(x, y, _)| P::new(x as f64 / 10.0, y as f64 / 10.0)).collect())
            .collect();
        let layers = kept.iter().map(|r| r.iter().map(|q| q.2).collect()).collect();
        Stitches { runs, layers, text, key }
    }

    /// Read them as they're written in the SVG. None for anything that
    /// isn't that: a number that isn't one, a point far outside any hoop,
    /// a run of one point, more points than a machine takes.
    pub fn parse(text: &str) -> Option<Arc<Stitches>> {
        let mut kept: Kept = Vec::new();
        let mut total = 0usize;
        for run in text.split(';') {
            let mut pts: Vec<(i64, i64, Layer)> = Vec::new();
            let mut layer = Layer::Top;
            for word in run.split_ascii_whitespace() {
                if let Some(of) = Layer::of(word) {
                    layer = of;
                    continue;
                }
                let (x, y) = word.split_once(',')?;
                let (x, y): (i64, i64) = (x.parse().ok()?, y.parse().ok()?);
                if !(-MAX_COORD..=MAX_COORD).contains(&x) || !(-MAX_COORD..=MAX_COORD).contains(&y) {
                    return None;
                }
                total += 1;
                if total > MAX_POINTS {
                    return None;
                }
                if pts.last().is_none_or(|l| (l.0, l.1) != (x, y)) {
                    pts.push((x, y, layer));
                }
            }
            if pts.len() < 2 {
                return None;
            }
            kept.push(pts);
        }
        (!kept.is_empty()).then(|| Arc::new(Self::from_grid(kept)))
    }

    /// As they're written in the SVG.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// A fingerprint of them: the same for the same points, whenever.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// The runs: needle points, units from the object's origin.
    pub fn runs(&self) -> &[Polyline] {
        &self.runs
    }

    /// What each needle point is of, run by run.
    pub fn layers(&self) -> &[Vec<Layer>] {
        &self.layers
    }

    /// How many needle points there are.
    pub fn count(&self) -> usize {
        self.runs.iter().map(Vec::len).sum()
    }

    /// The runs where they are in the design, for an object whose origin
    /// is `origin`.
    pub fn placed(&self, origin: P) -> Vec<Polyline> {
        self.runs
            .iter()
            .map(|r| r.iter().map(|&q| q + origin).collect())
            .collect()
    }

    /// The stitches turned and stretched as their object was: by the
    /// matrix `[a, b, c, d]` (x' = a·x + c·y, y' = b·x + d·y). None when
    /// that leaves nothing of them (the object was flattened).
    pub fn turned(&self, m: [f64; 4]) -> Option<Arc<Stitches>> {
        let runs: Vec<Polyline> = self
            .runs
            .iter()
            .map(|r| {
                r.iter()
                    .map(|q| P::new(m[0] * q.x + m[2] * q.y, m[1] * q.x + m[3] * q.y))
                    .collect()
            })
            .collect();
        Self::marked(&runs, &self.layers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> P {
        P::new(x, y)
    }

    #[test]
    fn what_each_point_is_of_is_written_with_it_and_follows_it() {
        use Layer::{Top, Travel, Underlay};
        let run = vec![p(0.0, 0.0), p(10.0, 0.0), p(20.0, 0.0), p(20.0, 0.0), p(30.0, 5.0), p(40.0, 5.0), p(50.0, 0.0)];
        let of = vec![Underlay, Underlay, Travel, Travel, Top, Top, Top];
        let s = Stitches::marked(std::slice::from_ref(&run), std::slice::from_ref(&of)).unwrap();
        assert_eq!(s.text(), "u 0,0 100,0 t 200,0 s 300,50 400,50 500,0");
        assert_eq!(s.layers(), [vec![Underlay, Underlay, Travel, Top, Top, Top]], "a point twice is one");
        let back = Stitches::parse(s.text()).unwrap();
        assert_eq!(*back, *s);
        assert_eq!(back.layers(), s.layers());
        // As they were before any were marked: all of them top stitching.
        let plain = Stitches::parse("0,0 100,0;5,5 6,6").unwrap();
        assert!(plain.layers().iter().flatten().all(|&l| l == Top));
        assert_eq!(plain.layers().iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
        // A second run begins as top stitching again.
        let two = Stitches::marked(&[run.clone(), run.clone()], &[of.clone()]).unwrap();
        assert!(two.text().contains(";0,0 100,0 200,0 300,50"), "{}", two.text());
        // Turned, each point is still what it was.
        let t = s.turned([0.0, 1.0, -1.0, 0.0]).unwrap();
        assert_eq!(t.layers(), s.layers());
        assert_eq!(t.runs()[0][1], p(0.0, 10.0));
    }

    #[test]
    fn stitches_are_written_and_read_back_the_same() {
        let runs = vec![
            vec![p(0.0, 0.0), p(25.04, -3.26), p(50.0, 0.0)],
            vec![p(-12.3, 40.0), p(-12.3, 70.0)],
        ];
        let s = Stitches::new(&runs).unwrap();
        assert_eq!(s.text(), "0,0 250,-33 500,0;-123,400 -123,700");
        assert_eq!(s.count(), 5);
        let back = Stitches::parse(s.text()).unwrap();
        assert_eq!(*back, *s);
        assert_eq!(back.key(), s.key());
        assert_eq!(back.runs()[0][1], p(25.0, -3.3), "on the grid they're kept on");
        // Where they are in the design.
        assert_eq!(s.placed(p(100.0, 10.0))[1][0], p(87.7, 50.0));
        assert_eq!(*Stitches::at_origin(&s.placed(p(100.0, 10.0)), p(100.0, 10.0)).unwrap(), *s);
    }

    #[test]
    fn what_isnt_stitches_isnt_read_as_them() {
        for bad in [
            "",
            "nonsense",
            "0,0",
            "0,0 1",
            "0,0 1,x",
            "0,0 10,10;5,5",
            "0,0 99999999,0",
            "0,0 1e3,0",
            "0,0 NaN,0",
        ] {
            assert!(Stitches::parse(bad).is_none(), "{bad:?}");
        }
        // A point twice running is one needle point.
        assert_eq!(Stitches::parse("0,0 0,0 10,0").unwrap().count(), 2);
        assert!(Stitches::new(&[vec![p(0.0, 0.0), p(0.001, 0.0)]]).is_none());
        assert!(Stitches::new(&[vec![p(0.0, 0.0), p(f64::NAN, 0.0)]]).is_none());
    }

    #[test]
    fn stitches_turn_and_stretch_with_their_object() {
        let s = Stitches::new(&[vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0)]]).unwrap();
        // A quarter turn.
        let t = s.turned([0.0, 1.0, -1.0, 0.0]).unwrap();
        assert_eq!(t.runs()[0], vec![p(0.0, 0.0), p(0.0, 10.0), p(-5.0, 10.0)]);
        assert_ne!(t.key(), s.key());
        // Twice as wide.
        let w = s.turned([2.0, 0.0, 0.0, 1.0]).unwrap();
        assert_eq!(w.runs()[0][2], p(20.0, 5.0));
        // Flattened to nothing.
        assert!(s.turned([0.0, 0.0, 0.0, 0.0]).is_none());
    }

    use crate::design::{PlanOptions, plan};
    use crate::geom::FillRule;
    use crate::params::{Kind, Params};
    use crate::svg::{Geometry, Part, Shape};

    fn shape(uid: usize, geometry: Geometry, kind: Kind, origin: P) -> Shape {
        Shape {
            id: format!("s{uid}"),
            part: Part::Fill,
            label: format!("s{uid}"),
            color: [200, 0, 0],
            paint: [200, 0, 0],
            geometry,
            params: Params { kind: Some(kind), ..Params::default() },
            uid,
            groups: Vec::new(),
            outline: false,
            origin,
            joined: Vec::new(),
            stitches: None,
        }
    }

    fn square(uid: usize, x: f64, y: f64, side: f64, kind: Kind) -> Shape {
        let ring = vec![p(x, y), p(x + side, y), p(x + side, y + side), p(x, y + side)];
        shape(uid, Geometry::Fill { rings: vec![ring], rule: FillRule::NonZero }, kind, p(x, y))
    }

    /// Three objects sewn in one thread, close enough that it's carried
    /// from each to the next: a fill, a satin across a bar, another fill.
    fn three() -> (Vec<Shape>, PlanOptions) {
        let bar = vec![p(130.0, 0.0), p(160.0, 0.0), p(160.0, 100.0), p(130.0, 100.0)];
        let shapes = vec![
            square(0, 0.0, 0.0, 100.0, Kind::Fill),
            shape(
                1,
                Geometry::Fill { rings: vec![bar], rule: FillRule::NonZero },
                Kind::Satin,
                p(130.0, 0.0),
            ),
            square(2, 190.0, 0.0, 100.0, Kind::Fill),
        ];
        let opt = PlanOptions { connect: 200.0, ..PlanOptions::default() };
        (shapes, opt)
    }

    fn near(a: &[Polyline], b: &[Polyline], tol: f64) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                x.len() == y.len() && x.iter().zip(y).all(|(q, r)| q.dist(*r) <= tol)
            })
    }

    #[test]
    fn an_objects_stitches_kept_as_they_are_sew_as_they_did() {
        let (mut shapes, opt) = three();
        let before = plan("t", &shapes, &opt);
        assert_eq!(before.blocks.len(), 1);
        assert_eq!(before.blocks[0].runs.len(), 1, "one piece of thread");
        assert_eq!(before.arrivals.len(), 2, "to the satin, and on to the second fill");
        for si in 0..3 {
            let own = before.shape_stitches(si);
            assert!(!own.is_empty(), "shape {si}");
            // Each one's stitches lifted out and kept with it: the design
            // is sewn as it was (to the grid they're kept on).
            let mut kept = shapes.clone();
            kept[si].stitches = Stitches::at_origin(&own, kept[si].origin);
            assert!(kept[si].stitches.is_some());
            let after = plan("t", &kept, &opt);
            for sj in 0..3 {
                assert!(
                    near(&after.shape_stitches(sj), &before.shape_stitches(sj), 0.08),
                    "shape {sj} with shape {si}'s stitches kept: {} runs, {} stitches (were {}, {})",
                    after.shape_stitches(sj).len(),
                    after.shape_stitches(sj).iter().map(Vec::len).sum::<usize>(),
                    before.shape_stitches(sj).len(),
                    before.shape_stitches(sj).iter().map(Vec::len).sum::<usize>(),
                );
            }
            assert_eq!(after.trim_count(), before.trim_count());
        }
        // Its own stitches don't include the way the thread came to it.
        let own = before.shape_stitches(1);
        let total: usize = (0..3).map(|s| before.shape_stitches(s).iter().map(Vec::len).sum::<usize>()).sum();
        assert!(total < before.stitch_count(), "the ways between them are nobody's own");
        assert!(
            own.iter().flatten().all(|q| q.x > 120.0 && q.x < 170.0),
            "all of them on the bar"
        );
        shapes[1].stitches = None;
    }

    #[test]
    fn the_plan_says_which_of_an_objects_stitches_are_underlay_and_travel() {
        use Layer::{Top, Travel, Underlay};
        let (shapes, opt) = three();
        let d = plan("t", &shapes, &opt);
        let count = |si: usize, l: Layer| {
            d.shape_stitches_marked(si).iter().flat_map(|(_, of)| of).filter(|&&x| x == l).count()
        };
        // Stitches between two points of one layer, longer than 2 mm (the
        // step from one row of underlay to the next is shorter): how many,
        // and how many of them lie along x.
        let along_x = |si: usize, l: Layer| {
            let (mut n, mut x) = (0, 0);
            for (run, of) in d.shape_stitches_marked(si) {
                for k in 1..run.len() {
                    let v = run[k] - run[k - 1];
                    if of[k] == l && of[k - 1] == l && v.len() > 20.0 {
                        n += 1;
                        x += (v.x.abs() > 3.0 * v.y.abs()) as usize;
                    }
                }
            }
            (n, x)
        };
        for si in [0, 2] {
            // A fill: rows of underlay across its top rows, sewn first.
            let (top, under) = (count(si, Top), count(si, Underlay));
            assert!(under > 20 && top > 5 * under, "fill {si}: {top} top, {under} underlay");
            let (n, x) = along_x(si, Top);
            assert!(n > 50 && x * 10 >= n * 9, "fill {si}'s top rows lie along x: {x} of {n}");
            let (n, x) = along_x(si, Underlay);
            assert!(n > 10 && x * 10 <= n, "fill {si}'s underlay lies across them: {x} of {n}");
            let (run, of) = &d.shape_stitches_marked(si)[0];
            assert_eq!(run.len(), of.len());
            assert_eq!(of[0], Underlay, "and is sewn first");
            assert_eq!(*of.last().unwrap(), Top);
        }
        // A satin column: its underlay, then the stitches across it.
        let (top, under) = (count(1, Top), count(1, Underlay));
        assert!(under >= 3 && top > 2 * under, "satin: {top} top, {under} underlay");
        let (n, x) = along_x(1, Top);
        assert!(n > 30 && x * 10 >= n * 9, "the satin's stitches lie across the bar: {x} of {n}");
        // Every point is of one layer, and none is the way to the object.
        for si in 0..3 {
            let all: usize = d.shape_stitches(si).iter().map(Vec::len).sum();
            assert_eq!(count(si, Top) + count(si, Underlay) + count(si, Travel), all);
        }
        // Kept with those marks, the object is sewn as it was.
        let mut kept = shapes.clone();
        let (runs, layers): (Vec<_>, Vec<_>) = d.shape_stitches_marked(0).into_iter().unzip();
        kept[0].stitches = Stitches::marked_at_origin(&runs, &layers, kept[0].origin);
        assert!(kept[0].stitches.as_ref().unwrap().text().starts_with("u "));
        let after = plan("t", &kept, &opt);
        assert!(near(&after.shape_stitches(0), &d.shape_stitches(0), 0.08));
        assert_eq!(after.trim_count(), d.trim_count());
    }

    /// A fill in two parts joined by a neck too thin to sew across: the
    /// thread is carried from one to the other under the fill.
    #[test]
    fn thread_carried_under_a_fill_between_its_parts_is_marked_travel() {
        use Layer::Travel;
        // Two squares 100 apart on the same row of a wide low bar, a notch
        // between them from above almost to the bottom.
        let ring = vec![
            p(0.0, 0.0), p(100.0, 0.0), p(100.0, 90.0), p(200.0, 90.0), p(200.0, 0.0),
            p(300.0, 0.0), p(300.0, 100.0), p(0.0, 100.0),
        ];
        let mut s = shape(0, Geometry::Fill { rings: vec![ring], rule: FillRule::NonZero }, Kind::Fill, p(0.0, 0.0));
        s.params.angle = Some(90.0);
        let d = plan("t", &[s], &PlanOptions::default());
        let marked = d.shape_stitches_marked(0);
        let travel = marked.iter().flat_map(|(_, of)| of).filter(|&&x| x == Travel).count();
        let all: usize = marked.iter().map(|(r, _)| r.len()).sum();
        assert!(travel > 0 && travel * 10 < all, "{travel} of {all}");
    }

    /// Three satin columns side by side in a group: sewn as one satin.
    fn columns() -> Vec<Shape> {
        (0..3)
            .map(|k| {
                let x = 20.0 * k as f64;
                let mut s = shape(
                    k,
                    Geometry::Stroke {
                        lines: vec![
                            (vec![p(x, 0.0), p(x, 100.0)], false),
                            (vec![p(x + 20.0, 0.0), p(x + 20.0, 100.0)], false),
                        ],
                        width: 20.0,
                    },
                    Kind::Satin,
                    p(x, 0.0),
                );
                s.part = Part::Stroke;
                s.groups = vec!["columns".into()];
                s.params.rails = Some((1, 2));
                s
            })
            .collect()
    }

    #[test]
    fn a_column_of_a_satin_sewn_as_one_keeps_its_own_stitches() {
        let shapes = columns();
        let opt = PlanOptions::default();
        let before = plan("t", &shapes, &opt);
        let count = |d: &crate::design::Design, si| d.shape_stitches(si).iter().map(Vec::len).sum::<usize>();
        for si in 0..3 {
            let own = before.shape_stitches(si);
            assert!(count(&before, si) > 20, "column {si}: {}", count(&before, si));
            let mut kept = shapes.clone();
            kept[si].stitches = Stitches::at_origin(&own, kept[si].origin);
            let after = plan("t", &kept, &opt);
            // Its own are as they were; the others are sewn once each,
            // about as they were (made again, round the one that's kept).
            assert!(near(&after.shape_stitches(si), &own, 0.08), "column {si}");
            for sj in (0..3).filter(|&sj| sj != si) {
                let (now, was) = (count(&after, sj) as f64, count(&before, sj) as f64);
                assert!(
                    now > was * 0.6 && now < was * 1.4,
                    "column {sj} with column {si}'s stitches kept: {now} stitches, were {was}"
                );
            }
            let (now, was) = (after.stitch_count() as f64, before.stitch_count() as f64);
            assert!(now < was * 1.25, "{now} stitches, were {was}");
            assert!(after.trim_count() <= before.trim_count() + 1, "{} trims", after.trim_count());
        }
    }

    #[test]
    fn edited_stitches_move_with_their_object_and_nothing_else_changes_them() {
        let (mut shapes, opt) = three();
        let run = vec![p(0.0, 0.0), p(20.0, 5.0), p(40.0, 0.0), p(60.0, 5.0)];
        shapes[1].stitches = Stitches::new(std::slice::from_ref(&run));
        let d = plan("t", &shapes, &opt);
        assert_eq!(d.shape_stitches(1), vec![run.iter().map(|&q| q + p(130.0, 0.0)).collect::<Vec<_>>()]);
        // Its stitch settings and its outline have no say.
        let mut other = shapes.clone();
        other[1].params.kind = Some(Kind::Fill);
        other[1].params.spacing = Some(1.0);
        assert_eq!(plan("t", &other, &opt).shape_stitches(1), d.shape_stitches(1));
        // Moved, they go with it.
        let mut moved = shapes.clone();
        moved[1].origin = p(130.0, 300.0);
        let m = plan("t", &moved, &opt);
        assert_eq!(m.shape_stitches(1)[0][1], p(150.0, 305.0));
        // Not sewn at all, when it isn't.
        let mut off = shapes.clone();
        off[1].params.kind = Some(Kind::Skip);
        assert!(plan("t", &off, &opt).shape_stitches(1).is_empty());
    }

    #[test]
    fn i64_min_coordinate_is_rejected_without_panic() {
        assert!(Stitches::parse("-9223372036854775808,0 10,0").is_none());
        assert!(Stitches::parse("0,-9223372036854775808 10,0").is_none());
    }
}
