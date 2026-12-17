//! Path clean-up across the document: VectorCraft's Smooth and Path Eraser
//! applied to objects, Join, and Object › Path › Clean Up.

use super::Document;
use crate::bezier::{self, BezPath};
use crate::pathtools::{self, End};
use anyhow::{Result, anyhow, bail};
use std::collections::HashSet;

/// What Clean Up takes out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CleanUp {
    /// Objects with nothing to them: a single point, or no length at all.
    pub stray: bool,
    /// Objects smaller than `speck` (design units) across: too small to sew.
    pub specks: bool,
    pub speck: f64,
    /// Points on top of each other, and points in the middle of straight lines.
    pub points: bool,
}

impl Default for CleanUp {
    fn default() -> Self {
        CleanUp {
            stray: true,
            specks: true,
            speck: 10.0,
            points: true,
        }
    }
}

/// What Clean Up found (or took out).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanUpReport {
    pub stray: usize,
    pub specks: usize,
    pub points: usize,
}

impl CleanUpReport {
    pub fn total(&self) -> usize {
        self.stray + self.specks + self.points
    }
}

/// Points closer than this (design units, 0.005 mm) are one point.
const SAME_POINT: f64 = 0.05;

impl Document {
    /// The objects at `indices` (one per SVG element, lettering left out),
    /// by uid, so the list survives edits that renumber them.
    fn editable_uids(&self, indices: &[usize]) -> Vec<usize> {
        let mut seen = HashSet::new();
        indices
            .iter()
            .filter_map(|&i| self.shapes.get(i).map(|s| (i, s)))
            .filter(|(_, s)| !self.lettering_ids.contains(&s.id) && seen.insert(s.id.clone()))
            .map(|(_, s)| s.uid)
            .collect()
    }

    /// Remove every part of the elements behind objects `uids`, in one go.
    fn delete_elements(&mut self, uids: &[usize]) -> Result<()> {
        let mut ids = HashSet::new();
        for &uid in uids {
            let s = self
                .shapes
                .iter()
                .find(|s| s.uid == uid)
                .ok_or_else(|| anyhow!("the object went away"))?;
            ids.insert(s.id.clone());
        }
        let idx: Vec<usize> = self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| ids.contains(&s.id))
            .map(|(i, _)| i)
            .collect();
        self.delete_many(&idx)
    }

    /// Rewrite the outlines of the objects at `indices` with `f` (`None`:
    /// leave it; an empty path: the object goes). One read of the SVG and
    /// one write. Returns (objects changed, objects removed).
    pub fn edit_paths_with(
        &mut self,
        indices: &[usize],
        mut f: impl FnMut(&BezPath) -> Option<BezPath>,
    ) -> Result<(usize, usize)> {
        self.edit_shape_paths(indices, |_, path| f(path))
    }

    pub(super) fn edit_shape_paths(
        &mut self,
        indices: &[usize],
        mut f: impl FnMut(&crate::svg::Shape, &BezPath) -> Option<BezPath>,
    ) -> Result<(usize, usize)> {
        let uids = self.editable_uids(indices);
        let paths = self.all_edit_paths();
        let mut edits = Vec::new();
        let mut gone = Vec::new();
        for uid in uids {
            let Some(i) = self.shapes.iter().position(|s| s.uid == uid) else {
                continue;
            };
            let Some(path) = &paths[i] else { continue };
            match f(&self.shapes[i], path) {
                Some(p) if p.iter().all(|sp| sp.anchors.len() < 2) => gone.push(uid),
                Some(p) => edits.push((i, p)),
                None => {}
            }
        }
        let changed = edits.len();
        self.set_paths(&edits)?;
        self.delete_elements(&gone)?;
        Ok((changed, gone.len()))
    }

    /// Object › Path › Reverse Direction: the outlines of the objects at
    /// `indices` each the other way round, so they sew from their other end.
    /// A satin moved off an open line is on its left or right of the way the
    /// line runs (see `Params::satin_position`): turned round, it keeps its
    /// side with the other number. (A closed line's is inside or out, which
    /// running the other way doesn't change.)
    pub fn reverse_paths(&mut self, indices: &[usize]) -> Result<()> {
        let mut elem_ids = HashSet::new();
        let mut anon_uids = HashSet::new();
        for &i in indices {
            if let Some(s) = self.shapes.get(i)
                && !self.lettering_ids.contains(&s.id)
            {
                if s.id.is_empty() {
                    anon_uids.insert(s.uid);
                } else {
                    elem_ids.insert(s.id.clone());
                }
            }
        }
        let flip: HashSet<usize> = self
            .shapes
            .iter()
            .filter(|s| {
                let targeted = if s.id.is_empty() {
                    anon_uids.contains(&s.uid)
                } else {
                    elem_ids.contains(&s.id)
                };
                targeted
                    && s.params.satin_position.is_some()
                    && matches!(&s.geometry, crate::svg::Geometry::Stroke { lines, .. }
                        if lines.iter().any(|(_, c)| !c))
            })
            .map(|s| s.uid)
            .collect();
        self.edit_paths_with(indices, |p| Some(p.iter().map(bezier::reversed).collect()))?;
        if flip.is_empty() {
            return Ok(());
        }
        for s in self.shapes.iter_mut().filter(|s| flip.contains(&s.uid)) {
            s.params.satin_position = s.params.satin_position.map(|v| 100.0 - v);
        }
        self.sync()
    }

    /// After an edit rewrote one of object `uid`'s lines: keep a satin moved
    /// off it (see `Params::satin_position`) on the side it was. `turned`:
    /// the line now runs the other way (an open line's position is left or
    /// right of the way it runs). `closed`: the line is now that ring, whose
    /// position is inside or out, so its left must be its inside to keep
    /// the number. Nothing to do on a satin left centered.
    pub fn keep_satin_side(&mut self, uid: usize, turned: bool, closed: Option<&bezier::SubPath>) -> Result<()> {
        let inside_left = |sp: &bezier::SubPath| {
            let n = sp.anchors.len();
            let pts: Vec<crate::geom::P> = (0..n)
                .flat_map(|k| {
                    let (a, b) = (&sp.anchors[k], &sp.anchors[(k + 1) % n]);
                    let mut v = bezier::sample(&[a.p, a.h_out, b.h_in, b.p], 8);
                    v.pop(); // (The next segment's first.)
                    v
                })
                .collect();
            crate::stitch::satin::left_is_inside(&pts)
        };
        let flip = turned ^ closed.is_some_and(|sp| !inside_left(sp));
        if !flip {
            return Ok(());
        }
        let Some(id) = self.shapes.iter().find(|s| s.uid == uid).map(|s| s.id.clone()) else {
            return Ok(());
        };
        let mut changed = false;
        for s in &mut self.shapes {
            let matches = s.uid == uid || (!id.is_empty() && s.id == id && s.part == crate::svg::Part::Stroke);
            if matches && s.params.satin_position.is_some() {
                s.params.satin_position = s.params.satin_position.map(|v| 100.0 - v);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        self.sync()
    }

    /// Clean Up: what `opt` finds across the document, taken out unless
    /// `dry_run`. Lettering is left alone.
    pub fn clean_up(&mut self, opt: &CleanUp, dry_run: bool) -> Result<CleanUpReport> {
        let mut report = CleanUpReport::default();
        let all: Vec<usize> = (0..self.shapes.len()).collect();
        let uids = self.editable_uids(&all);
        let paths = self.all_edit_paths();
        let mut gone = Vec::new();
        let mut edits = Vec::new();
        for uid in uids {
            let Some(i) = self.shapes.iter().position(|s| s.uid == uid) else {
                continue;
            };
            let Some(path) = &paths[i] else { continue };
            let points: usize = path.iter().map(|sp| sp.anchors.len()).sum();
            let b = bezier::bounds(path);
            let size = if b.is_empty() {
                0.0
            } else {
                b.width().max(b.height())
            };
            if points <= 1 || size <= SAME_POINT {
                if opt.stray {
                    report.stray += 1;
                    gone.push(uid);
                }
                continue;
            }
            if opt.specks && size < opt.speck {
                report.specks += 1;
                gone.push(uid);
                continue;
            }
            if opt.points
                && let Some((clean, n)) = pathtools::clean_path(path, SAME_POINT)
            {
                report.points += n;
                if clean.is_empty() {
                    gone.push(uid);
                } else {
                    edits.push((i, clean));
                }
            }
        }
        if dry_run {
            return Ok(report);
        }
        self.set_paths(&edits)?;
        self.delete_elements(&gone)?;
        Ok(report)
    }

    /// Join two open ends: end `a_end` of object `a` and `b_end` of object
    /// `b` (the same object, or two: then `b`'s outline joins `a`'s and `b`
    /// goes). Ends within `merge` (design units) become one point.
    pub fn join_ends(
        &mut self,
        a: usize,
        a_end: End,
        b: usize,
        b_end: End,
        merge: f64,
    ) -> Result<usize> {
        // Text joined point by point becomes plain paths first.
        let both = self.outlines_first(&[a, b])?;
        let (a, b) = match both.as_slice() {
            [x, y] => (*x, *y),
            [x] => (*x, *x),
            _ => bail!("nothing to join"),
        };
        let pa = self.edit_path(a)?;
        let same = self.shapes.get(a).map(|s| &s.id) == self.shapes.get(b).map(|s| &s.id);
        let (path, b_end) = if same {
            (pa, b_end)
        } else {
            let pb = self.edit_path(b)?;
            let shift = pa.len();
            let mut both = pa;
            both.extend(pb);
            (both, (b_end.0 + shift, b_end.1))
        };
        let joined = pathtools::join_ends(&path, a_end, b_end, merge)
            .ok_or_else(|| anyhow!("those ends can't be joined"))?;
        let (ua, ub) = (self.shapes[a].uid, self.shapes[b].uid);
        // (`a`'s line keeps its object's settings. Joined at its start, it
        // runs backwards into the join; its own two ends, it closes.)
        let closes = a_end.0 == b_end.0;
        let ring = closes.then(|| joined[a_end.0].clone());
        self.set_paths(&[(a, joined)])?;
        if !same {
            self.delete_elements(&[ub])?;
        }
        self.keep_satin_side(ua, !closes && a_end.1, ring.as_ref())?;
        self.shapes
            .iter()
            .position(|s| s.uid == ua)
            .ok_or_else(|| anyhow!("the object went away"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="40mm" viewBox="0 0 80 40">
      <path id="box" d="M0 0 L10 0 L20 0 L20 20 L0 20 Z" fill="#c00"/>
      <rect id="speck" x="40" y="10" width="0.4" height="0.4" fill="#00c"/>
      <path id="a" d="M30 30 L40 30" stroke="#000" fill="none"/>
      <path id="b" d="M45 30 L60 30" stroke="#000" fill="none"/>
    </svg>"##;

    #[test]
    fn a_reversed_line_keeps_its_satin_on_its_side() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
            <path id="top_satin_pos=80" d="M5 10 L55 10" fill="none" stroke="#000" stroke-width="2"/>
            <circle id="ring_satin_pos=80" cx="30" cy="28" r="8" fill="none" stroke="#000" stroke-width="2"/>
            <path id="plain_satin" d="M5 20 L55 20" fill="none" stroke="#000" stroke-width="2"/>
        </svg>"##;
        // Where a shape's satin reaches across, up and down.
        let span = |d: &Document, i: usize| {
            let ys: Vec<f64> = crate::design::satin_rails(&d.shapes[i])
                .into_iter()
                .flat_map(|r| {
                    let r = r.unwrap();
                    r.a.into_iter().chain(r.b).map(|q| q.y).collect::<Vec<_>>()
                })
                .collect();
            let lo = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            (lo, hi)
        };
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let before: Vec<_> = (0..3).map(|i| span(&d, i)).collect();
        d.reverse_paths(&[0, 1, 2]).unwrap();
        assert_eq!(d.shapes[0].params.satin_position, Some(20.0));
        assert_eq!(d.shapes[1].params.satin_position, Some(80.0));
        assert_eq!(d.shapes[2].params.satin_position, None);
        for i in 0..3 {
            let (a, b) = (before[i], span(&d, i));
            assert!((a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05, "{i}: {a:?} then {b:?}");
        }
        let again = Document::from_svg(&d.xml, "t", None).unwrap();
        assert_eq!(again.shapes[0].params.satin_position, Some(20.0));
    }

    /// Every rail point of object `i`'s satin.
    fn rail_points(d: &Document, i: usize) -> Vec<crate::geom::P> {
        crate::design::satin_rails(&d.shapes[i])
            .into_iter()
            .flat_map(|r| {
                let r = r.unwrap();
                r.a.into_iter().chain(r.b).collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn joining_at_a_lines_start_keeps_its_satin_on_its_side() {
        // Two lines along y = 10; the right one's satin all above it.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
            <path id="right_satin_pos=100" d="M30 10 L50 10" fill="none" stroke="#000" stroke-width="2"/>
            <path id="left" d="M10 10 L25 10" fill="none" stroke="#000" stroke-width="2"/>
        </svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let crate::svg::Geometry::Stroke { lines, .. } = &d.shapes[0].geometry else { panic!() };
        let y = lines[0].0[0].y;
        assert!(rail_points(&d, 0).iter().all(|q| q.y <= y + 1e-6));
        // Its start onto the other's end: it runs backwards into the join.
        let i = d.join_ends(0, (0, true), 1, (0, false), 0.1).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(d.shapes[i].params.satin_position, Some(0.0));
        assert!(rail_points(&d, i).iter().all(|q| q.y <= y + 1e-6), "still above");
        // Its end onto another's start: it runs on as it did.
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let i = d.join_ends(0, (0, false), 1, (0, true), 0.1).unwrap();
        assert_eq!(d.shapes[i].params.satin_position, Some(100.0));
    }

    #[test]
    fn closing_a_line_keeps_its_satin_on_its_side() {
        // A U open at the top, drawn down its left side or down its right,
        // its satin left of the way it runs: inside the U drawn down the
        // left (y down), outside it drawn down the right.
        for (d_attr, inside) in [("M10 10 L10 30 L30 30 L30 10", true), ("M30 10 L30 30 L10 30 L10 10", false)] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
                <path id="u_satin_pos=100" d="{d_attr}" fill="none" stroke="#000" stroke-width="2"/></svg>"##
            );
            let mut d = Document::from_svg(&svg, "t", None).unwrap();
            let crate::svg::Geometry::Stroke { lines, .. } = &d.shapes[0].geometry else { panic!() };
            let mut b = crate::geom::Bounds::empty();
            lines[0].0.iter().for_each(|&q| b.add(q));
            let eps = b.width() * 1e-3;
            let within = |q: &crate::geom::P| {
                q.x > b.min.x + eps && q.x < b.max.x - eps && q.y > b.min.y + eps && q.y < b.max.y - eps
            };
            let side = |d: &Document| {
                let pts = rail_points(d, 0);
                (pts.iter().any(within), pts.iter().all(|q| !within(q)))
            };
            // (Inside: some rail points are; outside: none.)
            assert_eq!(side(&d), (inside, !inside), "{d_attr} before");
            d.join_ends(0, (0, true), 0, (0, false), 0.1).unwrap();
            assert!(matches!(&d.shapes[0].geometry, crate::svg::Geometry::Stroke { lines, .. } if lines[0].1));
            assert_eq!(d.shapes[0].params.satin_position, Some(if inside { 100.0 } else { 0.0 }), "{d_attr}");
            assert_eq!(side(&d), (inside, !inside), "{d_attr} closed");
        }
    }

    fn find(d: &Document, id: &str) -> Option<usize> {
        let tagged = format!("{id}_");
        d.shapes
            .iter()
            .position(|s| s.id == id || s.id.starts_with(&tagged))
    }

    #[test]
    fn clean_up_counts_then_takes_out() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let found = d.clean_up(&CleanUp::default(), true).unwrap();
        assert_eq!(
            found,
            CleanUpReport {
                stray: 0,
                specks: 1,
                points: 1
            }
        );
        // A dry run changes nothing.
        assert!(find(&d, "speck").is_some());
        let done = d.clean_up(&CleanUp::default(), false).unwrap();
        assert_eq!(done, found);
        assert!(find(&d, "speck").is_none());
        let i = find(&d, "box").unwrap();
        assert_eq!(d.edit_path(i).unwrap()[0].anchors.len(), 4);
        assert_eq!(d.clean_up(&CleanUp::default(), true).unwrap().total(), 0);
    }

    #[test]
    fn joining_two_lines_makes_one_object() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let (a, b) = (find(&d, "a").unwrap(), find(&d, "b").unwrap());
        let n = d.shapes.len();
        let i = d.join_ends(a, (0, false), b, (0, true), 0.1).unwrap();
        assert_eq!(d.shapes.len(), n - 1);
        assert_eq!(find(&d, "a"), Some(i));
        let p = d.edit_path(i).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].anchors.len(), 4);
        assert!((p[0].anchors[3].p - p[0].anchors[0].p).len() > 250.0);
    }

    #[test]
    fn erasing_all_of_an_object_removes_it() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let a = find(&d, "a").unwrap();
        let (changed, gone) = d
            .edit_paths_with(&[a], |p| pathtools::erase_near(p, &|_| true, 1.0))
            .unwrap();
        assert_eq!((changed, gone), (0, 1));
        assert!(find(&d, "a").is_none());
    }

    #[test]
    fn clean_up_leaves_live_lettering_alone() {
        let mut d = Document::empty();
        let spec = crate::document::TextSpec {
            text: "Hi".into(),
            size_mm: 5.0,
            ..Default::default()
        };
        let i = d.add_lettering(&spec, (0.0, 0.0)).unwrap();
        assert!(d.lettering(i).is_some());
        let opt = CleanUp {
            stray: true,
            specks: true,
            speck: 1000.0,
            points: true,
        };
        let report = d.clean_up(&opt, false).unwrap();
        assert_eq!(report.total(), 0);
        assert_eq!(d.shapes.len(), 1);
        assert!(d.lettering(i).is_some());
    }
}
