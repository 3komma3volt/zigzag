//! Cutting by hand on the canvas, the tools of Illustrator's Eraser group
//! that ZigZag didn't have: the Scissors (split a path where it's clicked)
//! and the Eraser (rub out what's under a brush, or inside a box). After
//! VectorCraft's `path.split` and `path.eraseRegion`
//! (`crates/engine/src/cmd/draw2/cut.rs`), on this document's terms: an
//! object is an element of the SVG, its look is its thread and stitch
//! settings, and what's sewn later is in front.
//!
//! - The Scissors open a closed path at the point clicked (the same
//!   object, now starting and ending there), and split an open one in two:
//!   a path of one line becomes two objects, the second sewn straight after
//!   the first; a line among others in one path becomes two of its lines.
//! - The Eraser takes its area out of filled shapes (as the Knife's
//!   geometry, `build.rs`), and cuts lines where it passes over them (as
//!   the Path Eraser, `pathtools::erase_near`). A shape the rubbing parts
//!   becomes one object for each piece, as the Knife leaves it; one it only
//!   nibbles stays the object it was.

use super::Document;
use super::build::{Made, SAME, SLIVER, area_of, extent, fit, meet, off_segment, op, parts_kept, slight, touches};
use crate::bezier::{self, BezPath, SubPath};
use crate::boolean::{self, PathOp};
use crate::geom::{FillRule, P, Polyline, affine_inv};
use crate::params::Params;
use crate::svg::Part;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::{HashMap, HashSet};

/// What an Eraser stroke did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Erased {
    /// Objects that lost part of themselves (one parted into pieces
    /// counts once).
    pub changed: usize,
    /// Objects rubbed out entirely.
    pub gone: usize,
    /// The objects left of those it touched, and the pieces made.
    pub objects: Vec<usize>,
}

/// Attributes of an element that say where its outline is (and its id):
/// not copied onto the piece the Scissors cut off, which gets a path of
/// its own. Live corners and effects belong to the outline they were set
/// on, so they stay with the first piece.
const OUTLINE_ATTRS: &[&str] = &[
    "id", "d", "x", "y", "width", "height", "rx", "ry", "cx", "cy", "r", "x1", "y1", "x2", "y2",
    "points", "pathLength", "data-tl-corners", "data-tl-effect", "data-tl-path",
];

/// The settings of the first piece of something cut in two: where along
/// the outline sewing ends, and what follows it (a trim, a stop, how it
/// joins the next), go to the second; and where along the outline it
/// starts means nothing on an outline that changed.
fn first_piece(p: &Params) -> Params {
    Params {
        start: None,
        end: None,
        trim: None,
        stop: None,
        join: None,
        ..p.clone()
    }
}

/// The settings of the second piece.
fn second_piece(p: &Params) -> Params {
    Params {
        start: None,
        end: None,
        trim_before: None,
        keep: None,
        // (A way drawn to the object is the way to its first piece: this
        // one is come to from the cut.)
        via: None,
        ..p.clone()
    }
}

impl Document {
    /// The Scissors: cut object `i`'s outline at `t` along its segment
    /// from anchor `a` of subpath `s` (a point of it when `t` is 0 or 1).
    /// A closed subpath opens there; an open one is split in two, as two
    /// objects when it's all the path there is. Returns the objects the
    /// outline is now in.
    pub fn scissors(&mut self, i: usize, s: usize, a: usize, t: f64) -> Result<Vec<usize>> {
        let shape = self.shapes.get(i).ok_or_else(|| anyhow!("no object {i}"))?;
        if self.lettering(i).is_some() {
            bail!("text is cut once it's outlined (Type › Create Outlines)");
        }
        let uid = shape.uid;
        let mut path = self.edit_path(i)?;
        let sp = path.get(s).ok_or_else(|| anyhow!("no such line in the path"))?;
        let n = sp.anchors.len();
        let segments = if sp.closed { n } else { n.saturating_sub(1) };
        if n < 2 || a >= n || !t.is_finite() {
            bail!("no such point on the path");
        }
        // (Near enough to a point is that point: no sliver of a curve.)
        let k = if t <= 1e-6 {
            a
        } else if t >= 1.0 - 1e-6 {
            (a + 1) % n
        } else if a < segments {
            bezier::split(&mut path, s, a, t).1
        } else {
            bail!("no such point on the path");
        };
        let sp = path[s].clone();
        let len = sp.anchors.len();
        if sp.closed {
            // From the cut round to the cut again.
            let mut anchors: Vec<_> = (0..len).map(|j| sp.anchors[(k + j) % len]).collect();
            let mut last = anchors[0];
            last.h_out = last.p;
            anchors[0].h_in = anchors[0].p;
            anchors.push(last);
            path[s] = SubPath {
                anchors,
                closed: false,
            };
            self.set_path(i, &path)?;
            self.restyle(uid, first_piece_open);
            return Ok(self.uid_indices(&[uid]));
        }
        if k == 0 || k + 1 >= len {
            bail!("that's an end of the line already: cut it somewhere along it");
        }
        let mut left = sp.anchors[..=k].to_vec();
        left[k].h_out = left[k].p;
        let mut right = sp.anchors[k..].to_vec();
        right[0].h_in = right[0].p;
        let (left, right) = (
            SubPath {
                anchors: left,
                closed: false,
            },
            SubPath {
                anchors: right,
                closed: false,
            },
        );
        if path.len() > 1 {
            // A two-rail satin says which of its lines are its rails, by
            // their place in the path: a rail isn't cut in two (the
            // column would be read from its halves), and the lines after
            // the cut are one further on.
            let cut = s as u32 + 1;
            let rails = self.shapes[i].params.rails;
            if rails.is_some_and(|(a, b)| a == cut || b == cut) {
                bail!("that's a rail of a satin column, which is sewn between its two whole rails");
            }
            path[s] = left;
            path.insert(s + 1, right);
            self.set_path(i, &path)?;
            let past = |r: u32| if r > cut { r + 1 } else { r };
            let rails = rails.map(|(a, b)| (past(a), past(b)));
            let id = self.shapes.iter().find(|s| s.uid == uid).map(|s| s.id.clone());
            for s in self.shapes.iter_mut().filter(|s| Some(&s.id) == id.as_ref()) {
                s.params = first_piece_open(&s.params);
                s.params.rails = rails;
            }
            return Ok(self.uid_indices(&[uid]));
        }
        path[0] = left;
        self.set_path(i, &path)?;
        // (Stitches edited by hand were the whole line's: each piece is
        // sewn from its own outline.)
        let id = self.shapes[i].id.clone();
        for k in 0..self.shapes.len() {
            if self.shapes[k].id == id {
                self.set_stitches(k, None);
            }
        }
        self.add_after(uid, vec![right])
    }

    /// Change the settings of every part of the element object `uid` is.
    fn restyle(&mut self, uid: usize, f: fn(&Params) -> Params) {
        let Some(id) = self.shapes.iter().find(|s| s.uid == uid).map(|s| s.id.clone()) else {
            return;
        };
        for s in self.shapes.iter_mut().filter(|s| s.id == id) {
            s.params = f(&s.params);
        }
    }

    /// A copy of the element object `uid` is, with outline `piece`
    /// (design units) instead of its own, placed and sewn straight after
    /// it, with its look; the settings of each are a first and a second
    /// piece's. Returns the indices of the two.
    fn add_after(&mut self, uid: usize, piece: BezPath) -> Result<Vec<usize>> {
        self.sync()?;
        let i = self
            .shapes
            .iter()
            .position(|s| s.uid == uid)
            .ok_or_else(|| anyhow!("the object went away"))?;
        let id = self.shapes[i].id.clone();
        let tree = self.parsed()?;
        let (_, m) = self.usvg_path(&tree, i)?;
        let inv = affine_inv(m).ok_or_else(|| anyhow!("the object is squashed flat"))?;
        let name = self.name_of(i);
        let (at, el, new_id) = {
            let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
            let by_id = super::elements_by_id(&doc);
            let n = *by_id
                .get(id.as_str())
                .ok_or_else(|| anyhow!("element {id} not found"))?;
            let mut k = 2;
            let mut new_id = format!("{name}_#{k}");
            while by_id.contains_key(new_id.as_str()) {
                k += 1;
                new_id = format!("{name}_#{k}");
            }
            let mut attrs = String::new();
            for a in n.attributes() {
                if a.namespace().is_none()
                    && (OUTLINE_ATTRS.contains(&a.name())
                        || [crate::edited::ATTR, crate::edited::STROKE_ATTR].contains(&a.name()))
                {
                    continue;
                }
                attrs.push(' ');
                attrs.push_str(&self.xml[a.range()]);
            }
            let d = bezier::to_svg_d(&bezier::transform(&piece, inv));
            let el = format!(
                "<path id=\"{}\"{attrs} d=\"{}\"/>",
                super::xml_escape(&new_id),
                super::xml_escape(&d)
            );
            (n.range().end, el, new_id)
        };
        let looks: Vec<(Part, [u8; 3], Params)> = self
            .shapes
            .iter()
            .filter(|s| s.id == id)
            .map(|s| (s.part, s.color, s.params.clone()))
            .collect();
        let map = self.uid_map(&HashMap::new());
        self.xml = super::apply_edits(&self.xml, vec![(at..at, el)]);
        self.import(&map)?;
        let mut made = Vec::new();
        for s in &mut self.shapes {
            if s.id == new_id {
                if let Some((_, color, params)) = looks.iter().find(|l| l.0 == s.part) {
                    s.color = *color;
                    s.params = second_piece(params);
                }
                made.push(s.uid);
            } else if s.id == id {
                s.params = first_piece(&s.params);
            }
        }
        // Sewn straight after the first piece, whatever the design's order.
        let mut after = self
            .shapes
            .iter()
            .rposition(|s| s.id == id)
            .ok_or_else(|| anyhow!("the object went away"))?;
        for &m in &made {
            let Some(at) = self.shapes.iter().position(|s| s.uid == m) else {
                continue;
            };
            let s = self.shapes.remove(at);
            if at < after {
                after -= 1;
            }
            after += 1;
            self.shapes.insert(after, s);
        }
        self.sync()?;
        let mut out = self.uid_indices(&[uid]);
        out.extend(self.uid_indices(&made));
        Ok(out)
    }

    /// The Eraser: rub out `region` (rings, even-odd, design units) from
    /// the objects among `indices`. Filled shapes lose that area; lines
    /// lose the stretches where `under` holds (pieces shorter than
    /// `min_len` go too). Text is left alone.
    pub fn erase(
        &mut self,
        indices: &[usize],
        region: &[Polyline],
        under: &dyn Fn(P) -> bool,
        min_len: f64,
    ) -> Result<Erased> {
        let region = boolean::normalize(region, FillRule::EvenOdd);
        if parts_kept(&region).is_empty() {
            return Ok(Erased::default());
        }
        let reach = extent(&region);
        self.sync()?;
        // Each element once: as an area if it's a filled shape, else as
        // lines.
        let mut seen = HashSet::new();
        let (mut areas, mut lines) = (Vec::new(), Vec::new());
        for &i in indices {
            let Some(s) = self.shapes.get(i) else { continue };
            if self.lettering(i).is_some() || !seen.insert(s.id.clone()) {
                continue;
            }
            let filled = self
                .shapes
                .iter()
                .enumerate()
                .find(|(j, f)| f.id == s.id && self.builds(*j))
                .map(|(j, _)| j);
            match filled {
                Some(f) => areas.push(self.shapes[f].uid),
                // (A two-rail satin's rails are told by their place in its
                // path: rubbing a stretch out of one would leave the
                // column read from the wrong lines. It's left whole.)
                None if s.part == Part::Stroke && s.params.rails.is_none() => lines.push(s.uid),
                None => {}
            }
        }
        let mut out = Erased::default();
        let mut kept: Vec<usize> = Vec::new();
        // Lines first: what that takes away renumbers nothing it doesn't
        // name by uid below.
        if !lines.is_empty() {
            let idx = self.uid_indices(&lines);
            let before: HashSet<usize> = self.shapes.iter().map(|s| s.uid).collect();
            let (changed, gone) = self
                .edit_paths_with(&idx, |p| crate::pathtools::erase_near(p, under, min_len))?;
            out.changed += changed;
            out.gone += gone;
            let now: HashSet<usize> = self.shapes.iter().map(|s| s.uid).collect();
            kept.extend(lines.iter().filter(|u| now.contains(u) && before.contains(u)));
        }
        // The rubbing's edge, to tell the corners it makes in what's left.
        let edges: Vec<(P, P)> = region
            .iter()
            .flat_map(|r| (0..r.len()).map(move |k| (r[k], r[(k + 1) % r.len()])))
            .collect();
        let on_edge = |p: P| {
            p.x >= reach.0.x - SAME
                && p.x <= reach.1.x + SAME
                && p.y >= reach.0.y - SAME
                && p.y <= reach.1.y + SAME
                && edges.iter().any(|&(a, b)| off_segment(p, a, b) <= SAME)
        };
        let total = |rings: &[Polyline]| -> f64 {
            boolean::parts(rings, FillRule::EvenOdd)
                .iter()
                .map(|p| area_of(p))
                .sum()
        };
        let mut edits: Vec<(usize, BezPath)> = Vec::new();
        let mut made: Vec<(BezPath, usize, [u8; 3], Params, String)> = Vec::new();
        let mut parted: Vec<usize> = Vec::new();
        let mut gone: Vec<usize> = Vec::new();
        for i in self.uid_indices(&areas) {
            // (Its box first: tidying an outline is the costly part,
            // and most of a design is nowhere near the rubbing.)
            let near = match &self.shapes[i].geometry {
                crate::svg::Geometry::Fill { rings, .. } => meet(extent(rings), reach),
                crate::svg::Geometry::Stroke { lines, width } => {
                    let (lo, hi) = lines.iter().flat_map(|(l, _)| l).fold(
                        (P::new(f64::MAX, f64::MAX), P::new(f64::MIN, f64::MIN)),
                        |(lo, hi), p| (P::new(lo.x.min(p.x), lo.y.min(p.y)), P::new(hi.x.max(p.x), hi.y.max(p.y))),
                    );
                    let w = width.max(1.0);
                    meet((P::new(lo.x - w, lo.y - w), P::new(hi.x + w, hi.y + w)), reach)
                }
            };
            if !near {
                continue;
            }
            let area = self.clean_area(i);
            if area.is_empty() || !meet(extent(&area), reach) {
                continue;
            }
            let left = op(&area, &region, PathOp::MinusFront);
            if total(&area) - total(&left) <= SLIVER {
                kept.push(self.shapes[i].uid);
                continue;
            }
            // (Less the slight bits left against the rubbing's edge: a
            // shape of specks would be sewn as specks.)
            let pieces: Vec<Vec<Polyline>> = parts_kept(&left)
                .into_iter()
                .filter(|p| !(slight(p) && touches(p, &region)))
                .collect();
            if pieces.is_empty() {
                gone.push(self.shapes[i].uid);
                continue;
            }
            let mut corners = self.corners_of(i);
            for r in pieces.iter().flatten() {
                let n = r.len();
                corners.extend((0..n).filter_map(|k| {
                    let beside = [r[(k + n - 1) % n], r[(k + 1) % n]];
                    (on_edge(r[k]) && beside.iter().any(|&q| !on_edge(q))).then_some(r[k])
                }));
            }
            let whole = parts_kept(&area);
            if pieces.len() <= whole.len() {
                // Nibbled, not parted: the same object.
                let path = fit(&pieces.concat(), &corners);
                if path.is_empty() {
                    gone.push(self.shapes[i].uid);
                } else {
                    edits.push((i, path));
                    kept.push(self.shapes[i].uid);
                }
                continue;
            }
            // Parted: a piece each, as the Knife leaves them. The parts it
            // didn't touch stay one piece together.
            let size = |p: &[Polyline]| (area_of(p), p.len());
            let mut uncut: Vec<(f64, usize)> = whole.iter().map(|p| size(p)).collect();
            let (mut together, mut apart): (Vec<Polyline>, Vec<Vec<Polyline>>) =
                (Vec::new(), Vec::new());
            for piece in pieces {
                let (a, n) = size(&piece);
                match uncut
                    .iter()
                    .position(|&(b, m)| m == n && (a - b).abs() <= 1e-6 * b.max(1.0))
                {
                    Some(k) => {
                        uncut.swap_remove(k);
                        together.extend(piece);
                    }
                    None => apart.push(piece),
                }
            }
            if !together.is_empty() {
                apart.push(together);
            }
            let (color, params, name) =
                (self.shapes[i].color, self.made_params(i), self.name_of(i));
            let before = made.len();
            for piece in apart {
                let path = fit(&piece, &corners);
                if !path.is_empty() {
                    made.push((path, self.shapes[i].uid, color, params.clone(), name.clone()));
                }
            }
            // (A trim or a stop after the shape comes after the last of
            // its pieces.)
            let own = &self.shapes[i].params;
            if let Some(first) = made.get_mut(before) {
                first.3.trim_before = own.trim_before;
            }
            // (And a way drawn to the shape is the way to the first.)
            for m in made.iter_mut().skip(before + 1) {
                m.3.via = None;
            }
            if let Some(last) = made.last_mut() {
                (last.3.trim, last.3.stop, last.3.join) = (own.trim, own.stop, own.join);
            }
            parted.push(self.shapes[i].uid);
        }
        out.changed += edits.len();
        out.gone += gone.len();
        if !edits.is_empty() {
            self.set_paths(&edits)?;
        }
        if !made.is_empty() || !gone.is_empty() {
            out.changed += parted.len();
            // Each piece beside the shape it was cut from (an element until
            // it goes).
            let made: Vec<Made> = made
                .into_iter()
                .filter_map(|(path, of, color, params, name)| {
                    let beside = self.shapes.iter().position(|s| s.uid == of)?;
                    Some(Made {
                        path,
                        beside,
                        color,
                        params,
                        name,
                        keep: None,
                        line: None,
                    })
                })
                .collect();
            let mut going = gone.clone();
            going.extend(&parted);
            // (With their outlines: those ran round the shapes as they were.)
            let going = self.with_outlines(&self.uid_indices(&going));
            let new = self.insert_made(made, &going)?;
            kept.extend(new.iter().map(|&i| self.shapes[i].uid));
        }
        out.objects = self.uid_indices(&kept);
        Ok(out)
    }
}

/// [`first_piece`] for a closed outline opened: nothing follows it but
/// what followed it before, so only where sewing starts and ends goes
/// (the cut is where it starts now).
fn first_piece_open(p: &Params) -> Params {
    Params {
        start: None,
        end: None,
        ..p.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
      <rect id="box" x="10" y="10" width="40" height="20" fill="#2050c0"/>
      <path id="run" d="M 10 45 L 90 45" fill="none" stroke="#c02020" stroke-width="0.5"/>
      <circle id="ring" cx="75" cy="20" r="10" fill="none" stroke="#20a040" stroke-width="0.5"/>
      <rect id="last" x="60" y="50" width="5" height="5" fill="#000"/>
    </svg>"##;

    fn doc() -> Document {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        d.import(&HashMap::new()).unwrap();
        d
    }

    fn at(d: &Document, name: &str) -> usize {
        d.shapes
            .iter()
            .position(|s| s.id.starts_with(name))
            .unwrap_or_else(|| panic!("no {name}"))
    }

    fn reopen(d: &Document) -> Document {
        let mut e = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        e.offset = d.offset;
        e.import(&HashMap::new()).unwrap();
        e
    }

    /// A point of the document's, in design units, from one in the SVG
    /// (whose units are millimetres).
    fn pt(d: &Document, x: f64, y: f64) -> P {
        P::new(x * 10.0, y * 10.0) - d.offset
    }

    fn mm2(d: &Document, i: usize) -> f64 {
        total_area(&d.clean_area(i)) / 100.0
    }

    fn total_area(rings: &[Polyline]) -> f64 {
        boolean::parts(rings, FillRule::EvenOdd)
            .iter()
            .map(|p| area_of(p))
            .sum()
    }

    #[test]
    fn the_scissors_split_a_line_in_two_sewn_one_after_the_other() {
        let mut d = doc();
        let run = at(&d, "run");
        d.shapes[run].params.trim = Some(true);
        let n = d.shapes.len();
        let out = d.scissors(run, 0, 0, 0.25).unwrap();
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(d.shapes.len(), n + 1);
        let (a, b) = (out[0], out[1]);
        assert_eq!(b, a + 1, "the second piece is sewn straight after the first");
        assert_eq!(d.shapes[a].color, d.shapes[b].color);
        assert_eq!(d.shapes[a].params.kind, d.shapes[b].params.kind);
        assert_eq!(d.shapes[a].params.trim, None, "the trim follows the second piece");
        assert_eq!(d.shapes[b].params.trim, Some(true));
        let len = |d: &Document, i: usize| -> f64 {
            d.edit_path(i)
                .unwrap()
                .iter()
                .flat_map(|sp| sp.segments().into_iter().map(|(x, y)| sp.cubic(x, y)))
                .map(|c| c[0].dist(c[3]))
                .sum()
        };
        let (la, lb) = (len(&d, a), len(&d, b));
        assert!((la / (la + lb) - 0.5).abs() > 0.05, "cut where asked, not halfway");
        // (Straight: t = 0.25 is 3t² − 2t³ = 0.156 of the way.)
        assert!((la / (la + lb) - 0.15625).abs() < 0.01, "{la} {lb}");
        let e = reopen(&d);
        assert_eq!(e.shapes.len(), n + 1, "saved and read back");
        assert_eq!(e.shapes[b].params.trim, Some(true));
    }

    #[test]
    fn a_cut_lines_second_piece_takes_neither_its_drawn_way_nor_its_edited_stitches() {
        let mut d = doc();
        let run = at(&d, "run");
        d.shapes[run].params.via = Some(vec![
            crate::params::LinePoint::corner(20.0, 40.0),
            crate::params::LinePoint::corner(30.0, 40.0),
        ]);
        let mut own = d.plan().shape_stitches(run);
        own[0][1] = own[0][1] + P::new(10.0, 0.0);
        let s = crate::edited::Stitches::at_origin(&own, d.shapes[run].origin);
        d.set_stitches(run, s);
        assert!(d.shapes[run].stitches.is_some());
        let out = d.scissors(run, 0, 0, 0.5).unwrap();
        let (a, b) = (out[0], out[1]);
        assert!(d.shapes[a].params.via.is_some(), "the way drawn to it is the way to its first piece");
        assert_eq!(d.shapes[b].params.via, None, "the second is come to from the cut");
        assert!(d.shapes[a].stitches.is_none() && d.shapes[b].stitches.is_none(), "each sewn from its own outline");
        let svg = d.to_svg().unwrap();
        assert_eq!(svg.matches(crate::edited::STROKE_ATTR).count() + svg.matches(crate::edited::ATTR).count(), 0, "{svg}");
        // (Each piece's stitches keep to its own half.)
        let reach = |i: usize| d.plan().shape_stitches(i).iter().flatten().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
        let (ra, rb) = (reach(a), reach(b));
        assert!(ra.1 <= rb.0 + 1.0, "{ra:?} {rb:?}");
    }

    #[test]
    fn a_satin_columns_rail_isnt_cut_and_a_cut_before_its_rails_renumbers_them() {
        const RAILS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
          <path id="col" d="M10 80 L60 80 M10 90 L60 90 M10 94 L60 94" fill="none" stroke="#000" stroke-width="1"/>
        </svg>"##;
        let mut d = Document::from_svg(RAILS, "t", None).unwrap();
        d.import(&HashMap::new()).unwrap();
        let col = at(&d, "col");
        d.shapes[col].params.rails = Some((2, 3));
        let before = d.edit_path(col).unwrap().len();
        assert!(d.scissors(col, 1, 0, 0.5).is_err(), "a rail is left whole");
        assert_eq!(d.edit_path(col).unwrap().len(), before);
        let out = d.scissors(col, 0, 0, 0.5).unwrap();
        assert_eq!(d.edit_path(out[0]).unwrap().len(), before + 1);
        assert_eq!(d.shapes[out[0]].params.rails, Some((3, 4)), "the same two lines, one further on");
    }

    #[test]
    fn the_scissors_open_a_closed_path_where_clicked() {
        let mut d = doc();
        let ring = at(&d, "ring");
        let n = d.shapes.len();
        let p = d.edit_path(ring).unwrap();
        assert!(p[0].closed);
        let out = d.scissors(ring, 0, 1, 0.5).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(d.shapes.len(), n, "the same object");
        let q = d.edit_path(out[0]).unwrap();
        assert!(!q[0].closed, "opened");
        let ends = (q[0].anchors[0].p, q[0].anchors.last().unwrap().p);
        assert!(ends.0.dist(ends.1) < 0.01, "both ends at the cut");
        assert_eq!(q[0].anchors.len(), p[0].anchors.len() + 2);
    }

    #[test]
    fn the_scissors_wont_cut_at_an_end() {
        let mut d = doc();
        let run = at(&d, "run");
        assert!(d.scissors(run, 0, 0, 0.0).is_err());
        assert!(d.scissors(run, 0, 0, 1.0).is_err());
    }

    #[test]
    fn the_eraser_nibbles_a_fill_and_parts_one_it_crosses() {
        let mut d = doc();
        let box_ = at(&d, "box");
        let was = mm2(&d, box_);
        assert!((was - 800.0).abs() < 1.0, "{was}");
        // A dab on the top edge: the same object, less a bite.
        let dab = boolean::brush_area(&[pt(&d, 30.0, 10.0)], 40.0);
        let r = d.erase(&[box_], &dab, &|_| false, 1.0).unwrap();
        assert_eq!((r.changed, r.gone), (1, 0));
        assert_eq!(r.objects, vec![box_]);
        let bitten = mm2(&d, box_);
        assert!(bitten < was - 3.0 && bitten > was - 10.0, "{bitten}");
        // Right across it: two objects, each sewn as it was.
        let n = d.shapes.len();
        let line = [pt(&d, 30.0, 0.0), pt(&d, 30.0, 40.0)];
        let band = boolean::brush_area(&line, 20.0);
        let r = d.erase(&[at(&d, "box")], &band, &|_| false, 1.0).unwrap();
        assert_eq!(r.objects.len(), 2, "{r:?}");
        assert_eq!((r.changed, r.gone), (1, 0), "one object, parted");
        assert_eq!(d.shapes.len(), n + 1);
        let left: f64 = r.objects.iter().map(|&i| mm2(&d, i)).sum();
        // (A 2 mm band down 20 mm, less where it crosses the bite.)
        assert!(left > bitten - 41.0 && left < bitten - 33.0, "{left} vs {bitten}");
        for &i in &r.objects {
            assert_eq!(d.shapes[i].color, [0x20, 0x50, 0xc0]);
        }
        let e = reopen(&d);
        assert_eq!(e.shapes.len(), d.shapes.len());
    }

    #[test]
    fn the_eraser_cuts_lines_and_rubs_out_whats_wholly_under_it() {
        let mut d = doc();
        let (run, last) = (at(&d, "run"), at(&d, "last"));
        let line = [pt(&d, 50.0, 40.0), pt(&d, 50.0, 50.0)];
        let band = boolean::brush_area(&line, 20.0);
        let near = |q: P| (q.x - line[0].x).abs() <= 10.0;
        let r = d.erase(&[run, last], &band, &near, 1.0).unwrap();
        assert_eq!((r.changed, r.gone), (1, 0), "{r:?}");
        let path = d.edit_path(at(&d, "run")).unwrap();
        assert_eq!(path.len(), 2, "a gap in the line");
        // A box round the last shape: it's gone.
        let (a, b) = (pt(&d, 58.0, 48.0), pt(&d, 67.0, 57.0));
        let rect = vec![vec![a, P::new(b.x, a.y), b, P::new(a.x, b.y)]];
        let inside = |q: P| q.x >= a.x && q.x <= b.x && q.y >= a.y && q.y <= b.y;
        let last = at(&d, "last");
        let r = d.erase(&[last], &rect, &inside, 1.0).unwrap();
        assert_eq!(r.gone, 1);
        assert!(d.shapes.iter().all(|s| !s.id.starts_with("last")));
    }

    #[test]
    fn the_eraser_leaves_what_it_misses_alone() {
        let mut d = doc();
        let box_ = at(&d, "box");
        let svg = d.to_svg().unwrap();
        let dab = boolean::brush_area(&[pt(&d, 90.0, 5.0)], 20.0);
        let r = d.erase(&[box_], &dab, &|_| false, 1.0).unwrap();
        assert_eq!((r.changed, r.gone), (0, 0));
        assert_eq!(d.to_svg().unwrap(), svg);
    }
}
