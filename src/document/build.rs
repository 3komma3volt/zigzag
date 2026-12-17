//! Shapes made out of shapes, by hand on the canvas: the Knife (cut one
//! along a line drawn across it), the Blob Brush (paint one, joining the
//! fills in the same thread that the paint touches) and the Shape Builder
//! (make one of the parts overlapping shapes divide each other into).
//! After VectorCraft's `path.knife`, `path.blob` and `shapeBuilder.merge`,
//! on this document's own terms: an object is an element of the SVG, its
//! look is its thread and stitch settings, and what's in front is what's
//! sewn later.
//!
//! All three work on filled shapes (what's sewn as an area), as their
//! areas are: outlines flattened, combined, and curves fitted to the
//! result, like Pathfinder's.

use super::Document;
use super::paths::RESULT_TOL;
use crate::bezier::{self, Anchor, BezPath, SubPath};
use crate::boolean::{self, PathOp};
use crate::geom::{FillRule, IDENTITY, P, Polyline, affine_inv, affine_mul, point_inside};
use crate::params::{Kind, Params};
use crate::svg::{Geometry, Part};
use anyhow::{Context, Result, anyhow, bail};
use std::collections::{HashMap, HashSet};

/// Pieces smaller than this aren't kept (units²: a twentieth of a square
/// millimetre, less than one stitch covers): what two outlines that should
/// have met exactly leave between them.
pub(super) const SLIVER: f64 = 5.0;

/// How near a point of a result has to be to a corner of what it was made
/// from (or to the Knife's cut) to be that corner (or on it): units, well
/// over what the arithmetic moves a point by, well under a stitch.
pub(super) const SAME: f64 = 0.05;

/// How far `p` is from the line `a`–`b`.
pub(super) fn off_segment(p: P, a: P, b: P) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.dist(a + ab * t)
}

/// One ring of a result as a path: what `bezier::fit_outline` makes of it,
/// except that every point that was a corner of what the result was made
/// from (`corners`) is a corner still, and each stretch between two of
/// them is fitted by itself (a straight one stays a line). Left to itself
/// the fitting takes a ring of a few points for a curve drawn coarsely,
/// and rounds a hexagon into a circle.
fn fit_ring(ring: &[P], corners: &[P]) -> Option<SubPath> {
    let n = ring.len();
    let kept: Vec<usize> = (0..n)
        .filter(|&k| corners.iter().any(|c| c.dist(ring[k]) <= SAME))
        .collect();
    if kept.is_empty() {
        return bezier::fit_outline(ring, true, RESULT_TOL, 40.0);
    }
    let mut anchors: Vec<Anchor> = Vec::new();
    for (j, &from) in kept.iter().enumerate() {
        let to = kept[(j + 1) % kept.len()];
        // From one corner round to the next (all the way round, for the
        // only one).
        let mut run = vec![ring[from]];
        let mut k = (from + 1) % n;
        while k != to {
            run.push(ring[k]);
            k = (k + 1) % n;
        }
        run.push(ring[to]);
        let fitted = match run.len() {
            2 => None,
            _ => bezier::fit_outline(&run, false, RESULT_TOL, 40.0),
        };
        let mut stretch = match fitted {
            Some(sp) if sp.anchors.len() >= 2 => sp.anchors,
            _ => vec![Anchor::corner(ring[from]), Anchor::corner(ring[to])],
        };
        // (Its ends are the corners themselves, whatever the fitting made
        // of them.)
        let last = stretch.len() - 1;
        (stretch[0].p, stretch[last].p) = (ring[from], ring[to]);
        (stretch[0].h_in, stretch[last].h_out) = (ring[from], ring[to]);
        match anchors.last_mut() {
            Some(end) => {
                end.h_out = stretch[0].h_out;
                anchors.extend(stretch.into_iter().skip(1));
            }
            None => anchors = stretch,
        }
    }
    // Round to the first corner again: one point, not two.
    let end = anchors.pop()?;
    anchors.first_mut()?.h_in = end.h_in;
    (anchors.len() >= 2).then_some(SubPath {
        anchors,
        closed: true,
    })
}

/// The outline of a shape made out of others, as a path (see `fit_ring`).
pub(super) fn fit(rings: &[Polyline], corners: &[P]) -> BezPath {
    rings
        .iter()
        .filter(|r| r.len() >= 3)
        .filter_map(|r| fit_ring(r, corners))
        .collect()
}

/// The area of a shape given as its outline and then its holes.
pub(super) fn area_of(rings: &[Polyline]) -> f64 {
    let mut a: Vec<f64> = rings.iter().map(|r| boolean::ring_area(r)).collect();
    a.sort_by(|x, y| y.total_cmp(x));
    match a.split_first() {
        Some((outer, holes)) => (outer - holes.iter().sum::<f64>()).max(0.0),
        None => 0.0,
    }
}

/// Whether a part of an area is too slight to be a shape of its own, or to
/// be picked out as one: under a square millimetre, or on the whole
/// thinner than a fifth of a millimetre (nothing sews in that). Where one
/// shape's edge runs a hair inside another's, or outside it, what's
/// between them is this.
pub(super) fn slight(part: &[Polyline]) -> bool {
    let a = area_of(part);
    a < 100.0 || 2.0 * a < 2.0 * around(part)
}

/// The way round a part: the length of its outline and its holes'.
fn around(part: &[Polyline]) -> f64 {
    part.iter()
        .map(|r| {
            (0..r.len())
                .map(|k| r[k].dist(r[(k + 1) % r.len()]))
                .sum::<f64>()
        })
        .sum()
}

/// Whether part `a` comes right up to area `b`: a point of it on `b`'s edge.
pub(super) fn touches(a: &[Polyline], b: &[Polyline]) -> bool {
    a.iter().flatten().any(|&p| {
        b.iter()
            .any(|r| (0..r.len()).any(|k| off_segment(p, r[k], r[(k + 1) % r.len()]) <= 4.0 * SAME))
    })
}

/// The separate parts of an area that are worth keeping.
pub(super) fn parts_kept(rings: &[Polyline]) -> Vec<Vec<Polyline>> {
    boolean::parts(rings, FillRule::EvenOdd)
        .into_iter()
        .filter(|p| area_of(p) > SLIVER)
        .collect()
}

pub(super) fn op(a: &[Polyline], b: &[Polyline], op: PathOp) -> Vec<Polyline> {
    boolean::pathfinder(
        &[
            (a.to_vec(), FillRule::EvenOdd),
            (b.to_vec(), FillRule::EvenOdd),
        ],
        op,
    )
}

/// The box an area is in: its least corner and its greatest.
pub(super) fn extent(rings: &[Polyline]) -> (P, P) {
    rings.iter().flatten().fold(
        (P::new(f64::MAX, f64::MAX), P::new(f64::MIN, f64::MIN)),
        |(lo, hi), p| {
            (
                P::new(lo.x.min(p.x), lo.y.min(p.y)),
                P::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        },
    )
}

/// Whether two boxes overlap or touch.
pub(super) fn meet(a: (P, P), b: (P, P)) -> bool {
    a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y
}

/// A new object for [`Document::insert_made`]: its outline, the object
/// it goes beside (and is sewn just before), its thread and settings, the
/// name its id is made from, how many of that object's groups it stays in
/// (`None`: all), and for a line, its stroke width (mm).
pub(super) struct Made {
    pub path: BezPath,
    pub beside: usize,
    pub color: [u8; 3],
    pub params: Params,
    pub name: String,
    pub keep: Option<usize>,
    pub line: Option<f64>,
}

/// One of the parts that overlapping shapes divide each other into.
#[derive(Clone, Debug)]
pub struct Face {
    /// Its outline, and then its holes (design units).
    pub rings: Vec<Polyline>,
    /// The shapes that cover it, as places in the list they were given
    /// in: the last is the one in front. (A detail names only its own
    /// shape, whatever it lies on: see [`faces`].)
    pub sources: Vec<usize>,
}

impl Face {
    pub fn contains(&self, p: P) -> bool {
        point_inside(&self.rings, FillRule::EvenOdd, p)
    }
}

/// An area less the parts of it too slight to be a face.
fn sound(rings: Vec<Polyline>) -> Vec<Polyline> {
    boolean::parts(&rings, FillRule::EvenOdd)
        .into_iter()
        .filter(|p| !slight(p))
        .flatten()
        .collect()
}

/// The details of `areas` (back to front): the parts of each shape that
/// are slight as they were drawn, a thin line or a dot. They're the
/// artwork's, and no slivers left by one shape's edge running along
/// another's, so each is a face where it's seen: less what the shapes in
/// front of it cover, and whole across the edges of those it lies on.
/// It takes no part in the dividing either: nothing sews in a slot that
/// thin, so the shape under a line is left whole under it.
///
/// Returns the shapes less their details, and the details' faces, those
/// of the shape in front first.
fn details(areas: &[Vec<Polyline>]) -> (Vec<Vec<Polyline>>, Vec<Face>) {
    let mut rest = areas.to_vec();
    let mut own: Vec<Vec<Vec<Polyline>>> = vec![Vec::new(); areas.len()];
    for (k, shape) in areas.iter().enumerate() {
        // (One ring is one part, and most shapes are one that isn't slight.)
        if shape.len() == 1 && !slight(shape) {
            continue;
        }
        let (details, others): (Vec<_>, Vec<_>) = boolean::parts(shape, FillRule::EvenOdd)
            .into_iter()
            .partition(|p| area_of(p) > SLIVER && slight(p));
        if !details.is_empty() {
            rest[k] = others.into_iter().flatten().collect();
            own[k] = details;
        }
    }
    // How thick a part is on the whole.
    let thick = |part: &[Polyline]| 2.0 * area_of(part) / around(part).max(1e-9);
    let reaches: Vec<(P, P)> = rest.iter().map(|shape| extent(shape)).collect();
    let mut found = Vec::new();
    for (k, details) in own.into_iter().enumerate().rev() {
        if details.is_empty() {
            continue;
        }
        // Each with how thick it was drawn: what's left of one that a
        // shape in front runs along is a sliver, if it's under half that.
        let mut seen: Vec<(Vec<Polyline>, f64)> = details
            .into_iter()
            .map(|p| {
                let was = thick(&p);
                (p, was)
            })
            .collect();
        for (front, &reach) in rest[k + 1..].iter().zip(&reaches[k + 1..]) {
            let under = |part: &[Polyline]| {
                !parts_kept(&op(part, front, PathOp::Intersect)).is_empty()
            };
            // All of them against the shape at once (most are nowhere
            // near it), and one by one only where it's over any.
            let near: Vec<Polyline> = seen
                .iter()
                .filter(|(p, _)| meet(extent(p), reach))
                .flat_map(|(p, _)| p.iter().cloned())
                .collect();
            if near.is_empty() || !under(&near) {
                continue;
            }
            seen = seen
                .into_iter()
                .flat_map(|(p, was)| {
                    if !(meet(extent(&p), reach) && under(&p)) {
                        return vec![(p, was)];
                    }
                    parts_kept(&op(&p, front, PathOp::MinusFront))
                        .into_iter()
                        .filter(|left| thick(left) >= was / 2.0)
                        .map(|left| (left, was))
                        .collect()
                })
                .collect();
        }
        found.extend(seen.into_iter().map(|(rings, _)| Face {
            rings,
            sources: vec![k],
        }));
    }
    (rest, found)
}

/// The faces of `areas` (each a shape's rings, even-odd, back to front):
/// every connected part of the plane covered by the same set of them,
/// less the slivers between edges that nearly coincide; and before
/// those, each shape's details where they're seen (see `details`): a
/// point on a line that lies on a shape is in the line's face first.
pub fn faces(areas: &[Vec<Polyline>]) -> Vec<Face> {
    let (areas, details) = details(areas);
    // Each face so far, split by the next shape into what's inside it and
    // what isn't; and what of the shape none before it had covered.
    //
    // What's too slight to be a face goes as it's made, not at the end.
    // Between shapes nearly on top of each other are slivers, and a sliver
    // cut by a shape whose edge runs along it comes apart into thousands
    // of specks, every one of them cut again by each shape after: two
    // dozen such shapes took half a minute, and a dozen closer ones two.
    let mut all: Vec<(Vec<usize>, Vec<Polyline>)> = Vec::new();
    // What a shape has of its own is what's outside everything the shapes
    // before it cover, slivers and all. (Not what's outside the faces: the
    // slivers gone from among them would come back as its.) That's
    // outside those of them its box meets: taken from all of them joined,
    // every shape of a thousand scattered ones was cut by the whole
    // design so far, and they took seconds to divide.
    let reaches: Vec<(P, P)> = areas.iter().map(|shape| extent(shape)).collect();
    for (k, shape) in areas.iter().enumerate() {
        let mut next = Vec::with_capacity(all.len() * 2 + 1);
        let reach = reaches[k];
        for (sources, face) in all {
            // (Most faces of a big selection are nowhere near the shape.)
            if !meet(extent(&face), reach) {
                next.push((sources, face));
                continue;
            }
            let inside = op(&face, shape, PathOp::Intersect);
            if inside.is_empty() {
                next.push((sources, face));
                continue;
            }
            let outside = sound(op(&face, shape, PathOp::MinusFront));
            if !outside.is_empty() {
                next.push((sources.clone(), outside));
            }
            let inside = sound(inside);
            if !inside.is_empty() {
                let mut with = sources;
                with.push(k);
                next.push((with, inside));
            }
        }
        let near: Vec<_> = (0..k)
            .filter(|&j| meet(reaches[j], reach))
            .map(|j| (areas[j].clone(), FillRule::EvenOdd))
            .collect();
        let rest = sound(if near.is_empty() {
            shape.clone()
        } else {
            op(shape, &boolean::union(&near), PathOp::MinusFront)
        });
        if !rest.is_empty() {
            next.push((vec![k], rest));
        }
        all = next;
    }
    // (What's too slight to be a part is no face: it goes with whatever
    // is made of the faces beside it.)
    let divided = all.into_iter().flat_map(|(sources, rings)| {
        boolean::parts(&rings, FillRule::EvenOdd)
            .into_iter()
            .filter(|p| !slight(p))
            .map(move |rings| Face {
                rings,
                sources: sources.clone(),
            })
    });
    details.into_iter().chain(divided).collect()
}

impl Document {
    /// Whether object `i` is a filled shape these tools work on: an area
    /// that isn't text (which is its letters, and stays editable as text).
    pub fn builds(&self, i: usize) -> bool {
        self.shapes.get(i).is_some_and(|s| {
            s.part == Part::Fill
                && s.guides().is_none()
                && matches!(s.geometry, Geometry::Fill { .. })
        }) && self.lettering(i).is_none()
    }

    /// The corners of object `i`'s outline: its points that aren't smooth.
    pub(super) fn corners_of(&self, i: usize) -> Vec<P> {
        self.edit_path(i)
            .map(|path| {
                path.iter()
                    .flat_map(|sp| sp.anchors.iter())
                    .filter(|a| !a.is_smooth())
                    .map(|a| a.p)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The area of object `i`, even-odd.
    pub(super) fn clean_area(&self, i: usize) -> Vec<Polyline> {
        let (rings, rule) = self.area(i);
        boolean::normalize(&rings, rule)
    }

    /// New filled shapes, each beside an object and with a look, read back
    /// in together. Returns their indices.
    pub(super) fn insert_shapes(
        &mut self,
        made: Vec<(BezPath, usize, [u8; 3], Params, String)>,
        gone: &[usize],
    ) -> Result<Vec<usize>> {
        let made = made
            .into_iter()
            .map(|(path, beside, color, params, name)| Made {
                path,
                beside,
                color,
                params,
                name,
                keep: None,
                line: None,
            })
            .collect();
        self.insert_made(made, gone)
    }

    /// [`Document::insert_shapes`], each new object placed as its [`Made`]
    /// says, batched into one XML parse and one linear-time edit pass.
    pub(super) fn insert_made(&mut self, made: Vec<Made>, gone: &[usize]) -> Result<Vec<usize>> {
        // A cut must keep every surviving section. A zero-length path or
        // an SVG style can make a replacement disappear during import.
        if made.iter().any(|m| m.line.is_some()) {
            let mut next = self.clone();
            let count = made.len();
            let pieces = next.replace_made(made, gone)?;
            if pieces.len() != count {
                bail!("couldn't preserve every piece of the cut");
            }
            *self = next;
            Ok(pieces)
        } else {
            self.replace_made(made, gone)
        }
    }

    fn replace_made(&mut self, made: Vec<Made>, gone: &[usize]) -> Result<Vec<usize>> {
        // (Taking one path of a live trace away takes all of it.)
        self.require_editable_paths(gone.iter().copied())?;
        // Compute each next surviving neighbour once, including long
        // stretches replaced in their entirety by Divide.
        let gone_set: HashSet<usize> = gone.iter().copied().collect();
        let mut before = vec![None; self.shapes.len() + 1];
        for i in (0..self.shapes.len()).rev() {
            before[i] = if gone_set.contains(&i) { before[i + 1] } else { Some(self.shapes[i].uid) };
        }
        let slots: Vec<_> = made.iter().map(|m| before.get(m.beside).copied().flatten()).collect();
        let mut looks: Vec<(String, [u8; 3], Params)> = Vec::with_capacity(made.len());
        if !made.is_empty() {
            let base_m = self.mm_to_user()?;
            let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::with_capacity(made.len());
            {
                let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
                let by_id = super::elements_by_id(&doc);
                let mut used: HashSet<String> = by_id.keys().map(|s| (*s).to_string()).collect();
                let mut next_suffix: HashMap<String, usize> = HashMap::new();
                for m in made {
                    let mut paint = match m.line {
                        Some(w) => format!(
                            "fill=\"none\" stroke=\"#000\" stroke-width=\"{w}\" stroke-linejoin=\"round\" stroke-linecap=\"round\""
                        ),
                        None => "fill=\"#000\" fill-rule=\"evenodd\"".to_string(),
                    };
                    let d = bezier::to_svg_d(&bezier::transform(
                        &m.path,
                        [0.1, 0.0, 0.0, 0.1, 0.0, 0.0],
                    ));
                    let k = next_suffix.entry(m.name.clone()).or_insert(2);
                    let mut id = format!("{}_#{}", m.name, *k);
                    while used.contains(&id) {
                        *k += 1;
                        id = format!("{}_#{}", m.name, *k);
                    }
                    *k += 1;
                    used.insert(id.clone());
                    let s = self
                        .shapes
                        .get(m.beside)
                        .ok_or_else(|| anyhow!("no object {}", m.beside))?;
                    let orig = *by_id
                        .get(s.id.as_str())
                        .ok_or_else(|| anyhow!("element {} not found", s.id))?;
                    // A split stroke inherits the file's thread, including
                    // its original shades. Recolouring is checked at planning.
                    if m.line.is_some() && s.part == Part::Stroke {
                        use crate::formats::read::{THREAD_ATTR, VP3_ATTR};
                        for attr in [THREAD_ATTR, VP3_ATTR] {
                            if let Some(value) = orig.attribute(attr) {
                                paint.push_str(&format!(r#" {attr}="{}""#, super::xml_escape(value)));
                            }
                        }
                    }
                    // What holds it at the depth it's to go in: the element itself,
                    // or the ancestor just inside the last group kept.
                    let n = match m.keep {
                        None => orig,
                        Some(k) => {
                            let within = k.checked_sub(1).and_then(|k| s.groups.get(k));
                            orig.ancestors()
                                .filter(|a| a.is_element())
                                .find(|a| match a.parent_element() {
                                    Some(p) => match within {
                                        Some(g) => p.attribute("id") == Some(g.as_str()),
                                        None => p == doc.root_element(),
                                    },
                                    None => true,
                                })
                                .unwrap_or(orig)
                        }
                    };
                    // The groups it's in, outermost first, and what they do to
                    // what's inside them.
                    let groups: Vec<_> = n
                        .ancestors()
                        .skip(1)
                        .filter(|a| a.is_element() && *a != doc.root_element())
                        .collect();
                    let placed = if groups.iter().all(|g| g.tag_name().name() == "g") {
                        let inside = groups
                            .iter()
                            .rev()
                            .filter_map(|g| g.attribute("transform"))
                            .fold(IDENTITY, |all, t| {
                                affine_mul(all, super::edit::parse_transform(t))
                            });
                        affine_inv(inside).map(|out| (n.range().start, affine_mul(out, base_m)))
                    } else {
                        None
                    };
                    let (at, mat) = placed.unwrap_or_else(|| {
                        let top = orig
                            .ancestors()
                            .filter(|a| a.is_element())
                            .find(|a| a.parent_element().is_some_and(|p| p == doc.root_element()))
                            .unwrap_or(orig);
                        (top.range().start, base_m)
                    });
                    self.next_group += 1;
                    let el = format!(
                        "<g id=\"tl-drawing-{}\" transform=\"{}\"><path id=\"{}\" d=\"{d}\" {paint}/></g>\n",
                        self.next_group,
                        super::edit::fmt_matrix(mat),
                        super::xml_escape(&id)
                    );
                    edits.push((at..at, el));
                    looks.push((id, m.color, m.params));
                }
            }
            self.xml = super::apply_edits(&self.xml, edits);
        }
        if !gone.is_empty() {
            self.delete_many(gone)?;
        }
        let map = self.uid_map(&HashMap::new());
        self.import(&map)?;
        let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(self.shapes.len());
        for (i, s) in self.shapes.iter().enumerate() {
            id_to_idx.entry(s.id.as_str()).or_insert(i);
        }
        let mut assigns = Vec::with_capacity(looks.len());
        for (id, color, params) in looks {
            assigns.push((id_to_idx.get(id.as_str()).copied(), color, params));
        }
        let mut uids = Vec::with_capacity(assigns.len());
        for (idx, color, params) in assigns {
            match idx {
                Some(i) => {
                    Self::give_look(&mut self.shapes[i], color, params);
                    uids.push(Some(self.shapes[i].uid));
                }
                None => uids.push(None),
            }
        }
        // A custom sewing order can put all new paths last. Collect them
        // in creation order and splice each group before its neighbour.
        let mut created: HashMap<_, _> = uids.iter().flatten().map(|&uid| (uid, None)).collect();
        let mut kept = Vec::with_capacity(self.shapes.len());
        for shape in std::mem::take(&mut self.shapes) {
            if let Some(piece) = created.get_mut(&shape.uid) {
                *piece = Some(shape);
            } else {
                kept.push(shape);
            }
        }
        let mut groups: HashMap<Option<usize>, Vec<_>> = HashMap::new();
        for (uid, slot) in uids.iter().zip(slots) {
            if let Some(uid) = uid && let Some(Some(shape)) = created.remove(uid) {
                groups.entry(slot).or_default().push(shape);
            }
        }
        self.shapes.reserve(kept.len() + uids.len());
        for shape in kept {
            if let Some(batch) = groups.remove(&Some(shape.uid)) {
                self.shapes.extend(batch);
            }
            self.shapes.push(shape);
        }
        if let Some(batch) = groups.remove(&None) {
            self.shapes.extend(batch);
        }
        if !groups.is_empty() {
            bail!("a neighbouring shape disappeared during the edit");
        }
        self.sync()?;
        let uids: Vec<usize> = uids.into_iter().flatten().collect();
        let uid_to_idx: HashMap<usize, usize> = self
            .shapes
            .iter()
            .enumerate()
            .map(|(i, s)| (s.uid, i))
            .collect();
        Ok(uids
            .iter()
            .filter_map(|u| uid_to_idx.get(u).copied())
            .collect())
    }

    /// The settings of a shape made from object `i`: `fill_params`, less
    /// what was said of that object alone and means nothing on another
    /// outline (where along it sewing starts and ends) or would be said
    /// once too often (a trim or a stop after it).
    pub(super) fn made_params(&self, i: usize) -> Params {
        Params {
            start: None,
            end: None,
            trim: None,
            join: None,
            trim_before: None,
            stop: None,
            keep: None,
            ..self.fill_params(i)
        }
    }

    /// The Knife: cut fills, open lines and satin columns along `cut`, a
    /// line drawn across them (design units). A shape the line parts is
    /// replaced by its pieces, each sewn as it was; one the line only
    /// enters, or misses, is left as it is. (Of a shape in several parts,
    /// those the line doesn't part stay together, as one of the pieces.)
    /// Returns the pieces' indices. (A live trace is one thing, made again
    /// from its picture: it's left whole, as text is.)
    pub fn knife(&mut self, indices: &[usize], cut: &[P]) -> Result<Vec<usize>> {
        if cut.len() < 2 {
            bail!("draw the cut across a shape");
        }
        let uids: Vec<usize> = indices
            .iter()
            .filter(|&&i| self.trace_id(i).is_none())
            .filter(|&&i| {
                self.builds(i)
                    || self.shapes.get(i).is_some_and(|s| {
                        s.part == Part::Stroke && !s.outline && self.lettering(i).is_none()
                    })
            })
            .map(|&i| self.shapes[i].uid)
            .collect();
        self.sync()?;
        let line = [cut.to_vec()];
        let (lo, hi) = extent(&line);
        let pad = P::new(1., 1.); // allow for the flattened stroke's tolerance
        let mut paths = None;
        let mut made = Vec::new();
        let mut gone = Vec::new();
        let on_cut = |p: P| cut.windows(2).any(|w| off_segment(p, w[0], w[1]) <= SAME);
        for i in self.uid_indices(&uids) {
            if self.shapes[i].part == Part::Stroke {
                // Skip strokes whose bounds miss the drag, even when
                // nothing is selected and the entire design is in scope.
                let bounds = crate::svg::shapes_bounds(std::slice::from_ref(&self.shapes[i]));
                if !meet((lo - pad, hi + pad), (bounds.min, bounds.max)) {
                    continue;
                }
                let paths = paths.get_or_insert_with(|| self.all_edit_paths());
                if let Some(path) = &paths[i] {
                    let pieces = self.knife_stroke(i, path, cut);
                    if !pieces.is_empty() {
                        made.extend(pieces);
                        gone.push(i);
                    }
                }
                continue;
            }
            let (rings, rule) = self.area(i);
            let whole = boolean::parts(&rings, rule);
            let pieces: Vec<Vec<Polyline>> = boolean::slice(&rings, rule, &line);
            // (No more pieces than it had parts: the line parted none.)
            if pieces.len() <= whole.len() {
                continue;
            }
            // The parts the line left whole (each is there among the
            // pieces, the size it was) stay one piece together.
            let size = |p: &[Polyline]| (area_of(p), p.len());
            let mut uncut: Vec<(f64, usize)> = whole.iter().map(|p| size(p)).collect();
            let (mut together, mut apart): (Vec<Polyline>, Vec<Vec<Polyline>>) = (Vec::new(), Vec::new());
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
                    None if a > SLIVER => apart.push(piece),
                    None => {}
                }
            }
            if apart.len() < 2 {
                continue;
            }
            if !together.is_empty() {
                apart.push(together);
            }
            let (color, params, name) = (self.shapes[i].color, self.made_params(i), self.name_of(i));
            let mut corners = self.corners_of(i);
            let before = made.len();
            for piece in apart {
                // Where the cut meets the outline is a corner: each point
                // on the cut beside one that isn't.
                for r in &piece {
                    let n = r.len();
                    corners.extend((0..n).filter_map(|k| {
                        let beside = [r[(k + n - 1) % n], r[(k + 1) % n]];
                        (on_cut(r[k]) && beside.iter().any(|&q| !on_cut(q))).then_some(r[k])
                    }));
                }
                let path = fit(&piece, &corners);
                if !path.is_empty() {
                    made.push(Made {
                        path,
                        beside: i,
                        color,
                        params: params.clone(),
                        name: name.clone(),
                        keep: None,
                        line: None,
                    });
                }
            }
            if made.len() - before >= 2 {
                // (A trim or a stop after the shape comes after the last
                // of its pieces.)
                let own = &self.shapes[i].params;
                made[before].params.trim_before = own.trim_before;
                // (And a way drawn to the shape is the way to the first
                // of them: the rest are come to from the piece before.)
                for m in &mut made[before + 1..] {
                    m.params.via = None;
                }
                if let Some(last) = made.last_mut() {
                    (last.params.trim, last.params.stop, last.params.join) = (own.trim, own.stop, own.join);
                }
                gone.push(i);
            } else {
                made.truncate(before);
            }
        }
        if made.is_empty() {
            self.require_editable_paths(self.traces_in(indices, (lo, hi)))?;
            bail!("draw the cut across a shape, an open path or both edges of a satin column");
        }
        // (With their outlines: those ran round the shapes as they were.)
        let gone = self.with_outlines(&gone);
        self.insert_made(made, &gone)
    }

    /// The fills a Blob Brush stroke of `color` covering `region` joins,
    /// of `among`: those in that thread, with no outline of their own,
    /// that the paint overlaps; of them the one sewn last, and the others
    /// that follow one another back from it in the sewing order with
    /// nothing between them but more fills in that thread (joining them
    /// then changes nothing about what's sewn over what).
    fn blob_joins(&self, region: &[Polyline], color: [u8; 3], among: &[usize]) -> Vec<usize> {
        let stroke_ids: HashSet<&str> = self
            .shapes
            .iter()
            .filter(|s| s.part == Part::Stroke && !s.id.is_empty())
            .map(|s| s.id.as_str())
            .collect();
        let alike = |i: usize| {
            self.builds(i)
                && self.shapes[i].color == color
                && matches!(self.shapes[i].params.kind, None | Some(Kind::Fill))
                && (self.shapes[i].id.is_empty()
                    || !stroke_ids.contains(self.shapes[i].id.as_str()))
        };
        let region_box = extent(region);
        let touched: Vec<usize> = among
            .iter()
            .copied()
            .filter(|&i| alike(i))
            .filter(|&i| {
                let Geometry::Fill { rings, .. } = &self.shapes[i].geometry else {
                    return false;
                };
                if !meet(extent(rings), region_box) {
                    return false;
                }
                let both = op(&self.clean_area(i), region, PathOp::Intersect);
                !parts_kept(&both).is_empty()
            })
            .collect();
        let Some(&top) = touched.iter().max() else {
            return Vec::new();
        };
        let mut out = vec![top];
        for i in (0..top).rev() {
            if touched.contains(&i) {
                out.push(i);
            } else if !(alike(i) && self.shapes[i].groups == self.shapes[top].groups) {
                break;
            }
        }
        out.retain(|&i| self.shapes[i].groups == self.shapes[top].groups);
        out
    }

    /// The Blob Brush: a filled shape covering `region` (rings, even-odd,
    /// design units), in thread `color`. Where the paint overlaps fills in
    /// that thread among `among` (see `blob_joins`), it joins them: the
    /// one sewn last grows to take in the paint and the others, which go.
    /// Returns the painted shape's index, and whether it joined others.
    pub fn blob(
        &mut self,
        region: &[Polyline],
        color: [u8; 3],
        among: &[usize],
    ) -> Result<(usize, bool)> {
        let region = boolean::normalize(region, FillRule::EvenOdd);
        if parts_kept(&region).is_empty() {
            bail!("nothing painted");
        }
        let among: Vec<usize> = among
            .iter()
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.sync()?;
        let among = self.uid_indices(&among);
        let joins = self.blob_joins(&region, color, &among);
        let Some(&keep) = joins.first() else {
            let path = bezier::from_rings(&region, RESULT_TOL);
            return Ok((self.add_drawing_path(&path, color, Kind::Fill)?, false));
        };
        let mut all = vec![(region, FillRule::EvenOdd)];
        all.extend(
            joins
                .iter()
                .map(|&i| (self.clean_area(i), FillRule::EvenOdd)),
        );
        let corners: Vec<P> = joins.iter().flat_map(|&i| self.corners_of(i)).collect();
        let path = fit(&boolean::union(&all), &corners);
        if path.is_empty() {
            bail!("nothing painted");
        }
        let uid = self.shapes[keep].uid;
        let others: Vec<usize> = joins.iter().copied().filter(|&i| i != keep).collect();
        self.set_path(keep, &path)?;
        if !others.is_empty() {
            let others: Vec<usize> = {
                let uids: Vec<usize> = others.iter().map(|&i| self.shapes[i].uid).collect();
                self.uid_indices(&uids)
            };
            self.delete_many(&others)?;
        }
        let at = self
            .shapes
            .iter()
            .position(|s| s.uid == uid)
            .ok_or_else(|| anyhow::anyhow!("the painted shape has no area"))?;
        Ok((at, true))
    }

    /// The filled shapes among `indices` that the Shape Builder works on,
    /// back to front, and the faces they divide each other into (each
    /// face's sources are places in that list).
    pub fn builder_faces(&self, indices: &[usize]) -> (Vec<usize>, Vec<Face>) {
        let mut inputs: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&i| self.builds(i))
            .collect();
        inputs.sort_unstable();
        inputs.dedup();
        let areas: Vec<Vec<Polyline>> = inputs.iter().map(|&i| self.clean_area(i)).collect();
        (inputs, faces(&areas))
    }

    /// The Shape Builder: the faces of the filled shapes among `indices`
    /// that the points of `along` are in (a click's one point, or a drag's
    /// path) become one shape, with the look of the shape in front where
    /// the drag began; with `erase`, they're taken away instead. Each
    /// shape that covered any of them keeps what's left of itself, as the
    /// object it was (or goes, if nothing is). Returns the indices of
    /// every shape given that's still there, and the new one's.
    pub fn shape_builder(
        &mut self,
        indices: &[usize],
        along: &[P],
        erase: bool,
    ) -> Result<Vec<usize>> {
        self.require_unguided_outlines(indices)?;
        let uids: Vec<usize> = indices
            .iter()
            .filter(|&&i| self.builds(i))
            .map(|&i| self.shapes[i].uid)
            .collect();
        if uids.is_empty() {
            bail!("select the overlapping shapes first");
        }
        self.sync()?;
        let (inputs, faces) = self.builder_faces(&self.uid_indices(&uids));
        // The faces touched, in the order the drag reached them.
        let mut touched: Vec<usize> = Vec::new();
        for &p in along {
            if let Some(f) = faces.iter().position(|f| f.contains(p))
                && !touched.contains(&f)
            {
                touched.push(f);
            }
        }
        let Some(&first) = touched.first() else {
            bail!("no part of the selected shapes there");
        };
        let merged = boolean::union(
            &touched
                .iter()
                .map(|&f| (faces[f].rings.clone(), FillRule::EvenOdd))
                .collect::<Vec<_>>(),
        );
        // Each shape that covered a touched face: what's left of it.
        let mut covering: Vec<usize> = touched
            .iter()
            .flat_map(|&f| faces[f].sources.iter().copied())
            .collect();
        covering.sort_unstable();
        covering.dedup();
        // The look where the drag began: the shape in front there.
        let look = inputs[*faces[first].sources.last().expect("a face has a source")];
        // (Where two outlines cross is a sharp turn, and found as one.)
        let corners: Vec<P> = inputs.iter().flat_map(|&i| self.corners_of(i)).collect();
        let new = (!erase).then(|| {
            (
                fit(&merged, &corners),
                self.shapes[look].color,
                self.made_params(look),
                self.name_of(look),
                self.shapes[look].uid,
            )
        });
        if let Some((path, ..)) = &new
            && path.is_empty()
        {
            bail!("nothing would be left");
        }
        let mut edits: Vec<(usize, BezPath)> = Vec::new();
        let mut gone: Vec<usize> = Vec::new();
        for &k in &covering {
            let i = inputs[k];
            // (Less the slight bits left against the edge of what was
            // taken: a shape of specks would be sewn as specks.)
            let left = op(&self.clean_area(i), &merged, PathOp::MinusFront);
            let left: Vec<Polyline> = parts_kept(&left)
                .into_iter()
                .filter(|p| !(slight(p) && touches(p, &merged)))
                .flatten()
                .collect();
            let path = fit(&left, &corners);
            if path.is_empty() {
                gone.push(self.shapes[i].uid);
            } else {
                edits.push((i, path));
            }
        }
        // (A click on the only face of a shape standing clear of the
        // others would put the same shape back: nothing to do.)
        if !erase && touched.len() == 1 && faces[first].sources.len() == 1 && edits.is_empty() {
            bail!("that's the whole of a shape already");
        }
        if !edits.is_empty() {
            self.set_paths(&edits)?;
        }
        let mut made = Vec::new();
        if let Some((path, color, params, name, look)) = new {
            // Beside the shape it takes after (which may be about to go:
            // it's an element until then).
            let behind = self.shapes.iter().position(|s| s.uid == look).unwrap_or(0);
            made.push((path, behind, color, params, name));
        }
        // (With their outlines: those ran round the shapes as they were.)
        let gone = self.with_outlines(&self.uid_indices(&gone));
        let new_at = self.insert_shapes(made, &gone)?;
        let mut out = self.uid_indices(&uids);
        out.extend(new_at);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Squares side by side or overlapping, each `(id, x, y, side mm, fill)`.
    fn doc(squares: &[(&str, f64, f64, f64, &str)]) -> Document {
        let body: String = squares
            .iter()
            .map(|(id, x, y, w, fill)| {
                format!(
                    r#"<rect id="{id}" x="{x}" y="{y}" width="{w}" height="{w}" fill="{fill}"/>"#
                )
            })
            .collect();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60">{body}</svg>"#
        );
        Document::from_svg(&svg, "t", None).unwrap()
    }

    fn at(d: &Document, name: &str) -> usize {
        d.shapes
            .iter()
            .position(|s| s.id.starts_with(name))
            .unwrap_or_else(|| panic!("no {name}"))
    }

    /// The area of object `i`, mm².
    fn mm2(d: &Document, i: usize) -> f64 {
        let (rings, rule) = d.area(i);
        boolean::parts(&rings, rule)
            .iter()
            .map(|p| area_of(p))
            .sum::<f64>()
            / 100.0
    }

    /// A point of the document (mm from its corner) in design units.
    fn pt(d: &Document, x: f64, y: f64) -> P {
        P::new(x * 10.0, y * 10.0) - d.offset
    }

    #[test]
    fn faces_are_the_parts_shapes_divide_each_other_into() {
        let sq = |x: f64, y: f64, w: f64| -> Vec<Polyline> {
            vec![vec![
                P::new(x, y),
                P::new(x + w, y),
                P::new(x + w, y + w),
                P::new(x, y + w),
            ]]
        };
        // Two overlapping: each one's own part, and the overlap (which
        // both cover, the second in front).
        let f = faces(&[sq(0.0, 0.0, 100.0), sq(50.0, 0.0, 100.0)]);
        assert_eq!(f.len(), 3);
        let of = |s: &[usize]| f.iter().find(|x| x.sources == s).map(|x| area_of(&x.rings));
        assert!((of(&[0]).unwrap() - 5000.0).abs() < 1.0);
        assert!((of(&[1]).unwrap() - 5000.0).abs() < 1.0);
        assert!((of(&[0, 1]).unwrap() - 5000.0).abs() < 1.0);
        // A bar across a square parts what's left of it in two: two faces
        // of the square alone.
        let bar = vec![vec![
            P::new(-10.0, 40.0),
            P::new(110.0, 40.0),
            P::new(110.0, 60.0),
            P::new(-10.0, 60.0),
        ]];
        let f = faces(&[sq(0.0, 0.0, 100.0), bar]);
        assert_eq!(f.iter().filter(|x| x.sources == [0]).count(), 2);
        assert_eq!(f.iter().filter(|x| x.sources == [0, 1]).count(), 1);
        assert_eq!(f.iter().filter(|x| x.sources == [1]).count(), 2);
        // Apart: one face each; one inside another: the ring and the middle.
        assert_eq!(faces(&[sq(0.0, 0.0, 10.0), sq(50.0, 0.0, 10.0)]).len(), 2);
        let f = faces(&[sq(0.0, 0.0, 100.0), sq(40.0, 40.0, 20.0)]);
        assert_eq!(f.len(), 2);
        assert!(f.iter().any(|x| x.sources == [0] && x.rings.len() == 2));
    }

    #[test]
    fn what_is_made_of_a_fill_keeps_its_direction_line_where_it_lies() {
        // A fill that's been moved (its element has an origin of its own),
        // with a line bent across its middle.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><g transform="translate(40,30)"><path id="blob_fill_guide=0:10+10:14:-3:0:3:0+20:10" d="M0 0 H20 V20 H0 Z" fill="#c00"/></g></svg>"##;
        let ends = |s: &crate::svg::Shape| {
            let line = crate::design::fill_line(s).expect("a line");
            (line[0], line[line.len() - 1])
        };
        let same = |a: (P, P), b: (P, P)| a.0.dist(b.0) < 0.2 && a.1.dist(b.1) < 0.2;
        // Cut in two: the line lies across both pieces as it did.
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let was = ends(&d.shapes[0]);
        let mid = was.0.lerp(was.1, 0.5);
        let made = d.knife(&[0], &[mid + P::new(0.0, -300.0), mid + P::new(0.0, 300.0)]).unwrap();
        assert_eq!(made.len(), 2);
        for &i in &made {
            assert!(same(ends(&d.shapes[i]), was), "{:?} vs {was:?}", ends(&d.shapes[i]));
        }
        // And after a save and reopen.
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        for s in &again.shapes {
            assert!(same(ends(s), was), "reopened: {:?} vs {was:?}", ends(s));
        }
        // Offset Path: the new shape's line is the old one's.
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let made = d.offset_path(&[0], 20.0).unwrap();
        for &i in &made {
            assert!(same(ends(&d.shapes[i]), was), "offset: {:?} vs {was:?}", ends(&d.shapes[i]));
        }
    }

    /// An outline whose straight edge runs out to a point and comes back
    /// across itself (a drawing from a real design) has a loop there: one
    /// long straight edge, and a curve. A cut across the rest keeps the
    /// loop the size it was, and the pieces add up to the shape. (The
    /// loop's straight edge was fitted as a curve bulging far out of it:
    /// five times its size.)
    #[test]
    fn the_knife_keeps_a_loop_made_by_a_long_straight_edge_its_size() {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="-50 -50 100 100"><path id="a_fill" d="{DRAWN}" fill="#282828"/></svg>"##,
            DRAWN = "M-9.4 0.6 C-8.444 0.174 -7.344 0.049 -6.5 -0.6 C-6.087 -0.918 -5.811 -1.38 -5.4 -1.7 C-4.448 -2.441 -3.275 -2.788 -2.1 -3 C0.032 -3.385 2.282 -3.127 4.1 -1.9 C4.533 -1.608 4.88 -1.208 5.3 -0.9 C6.279 -0.182 7.434 0.233 8.5 0.8 C11.37 2.327 17.1 5.4 17.1 5.4 C17.1 5.4 18.117 5.072 18.5 4.7 C19.583 3.647 18.615 2.155 18.4 0.9 C18.031 -1.25 16.625 -3.015 15.8 -5 C14.165 -8.936 12.815 -12.981 11.4 -17 C10.756 -18.83 9.789 -20.565 9.5 -22.5 C8.987 -25.941 9.218 -29.61 11.3 -32.5 C12.349 -33.956 14.28 -34.518 15.3 -36 C15.69 -36.567 16.3 -37.8 16.3 -37.8 L-19.15 -46 C-19.15 -46 15.141 -42.197 14.8 -38.9 C14.772 -38.634 12.932 -38.96 12 -38.9 C4.183 -38.397 -1.35 -32.339 -6.2 -26.7 C-10.277 -21.959 -12.649 -16.113 -14.8 -10.3 C-15.517 -8.361 -15.897 -6.308 -16.7 -4.4 C-17.383 -2.776 -18.573 -1.392 -19.1 0.3 C-19.524 1.661 -20.956 3.196 -19.8 4.5 C-19.361 4.996 -18.1 5.4 -18.1 5.4 C-18.1 5.4 -12.431 1.95 -9.4 0.6 Z"
        );
        let mut d = Document::from_svg(&svg, "t", None).unwrap();
        let (rings, rule) = d.area(0);
        assert_eq!(boolean::parts(&rings, rule).len(), 2, "the body and the loop");
        let whole = mm2(&d, 0);
        let pieces = d
            .knife(&[0], &[pt(&d, 20.0, 38.2), pt(&d, 80.0, 38.2)])
            .unwrap();
        assert_eq!(pieces.len(), 3, "two of the body, and the loop");
        let sum: f64 = pieces.iter().map(|&k| mm2(&d, k)).sum();
        assert!((sum - whole).abs() < whole * 0.01, "{sum} of {whole}");
    }

    #[test]
    fn the_knife_parts_a_shape_and_each_piece_sews_as_it_did() {
        let mut d = doc(&[
            ("a_fill_a=30", 10.0, 10.0, 20.0, "#c00"),
            ("b", 40.0, 40.0, 10.0, "#00c"),
        ]);
        let (a, b) = (at(&d, "a"), at(&d, "b"));
        assert_eq!(d.shapes[a].params.angle, Some(30.0));
        let color = d.shapes[a].color;
        // Across `a`, a third of the way down, and well clear of `b`.
        let cut = [pt(&d, 5.0, 16.0), pt(&d, 35.0, 16.0)];
        let pieces = d.knife(&[a, b], &cut).unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(d.shapes.len(), 3, "a's two pieces, and b");
        let mut areas: Vec<f64> = pieces.iter().map(|&i| mm2(&d, i)).collect();
        areas.sort_by(f64::total_cmp);
        assert!(
            (areas[0] - 120.0).abs() < 1.0 && (areas[1] - 280.0).abs() < 1.0,
            "{areas:?}"
        );
        for &i in &pieces {
            assert_eq!(d.shapes[i].color, color);
            assert_eq!(d.shapes[i].params.angle, Some(30.0));
            assert_eq!(d.shapes[i].params.kind, Some(Kind::Fill));
        }
        assert!((mm2(&d, at(&d, "b")) - 100.0).abs() < 0.5, "b as it was");
        // It all comes back from the file.
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(again.shapes.len(), 3);
        assert_eq!(
            again
                .shapes
                .iter()
                .filter(|s| s.params.angle == Some(30.0))
                .count(),
            2
        );
        // A cut that stops inside, or misses, or is a point: nothing, and
        // the document as it was.
        let mut d = doc(&[("a", 10.0, 10.0, 20.0, "#c00")]);
        let before = d.to_svg().unwrap();
        assert!(
            d.knife(&[0], &[pt(&d, 5.0, 16.0), pt(&d, 20.0, 16.0)])
                .is_err()
        );
        assert!(
            d.knife(&[0], &[pt(&d, 5.0, 50.0), pt(&d, 35.0, 50.0)])
                .is_err()
        );
        assert!(d.knife(&[0], &[pt(&d, 5.0, 16.0)]).is_err());
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(d.to_svg().unwrap(), before);
        // Two cuts in one line (down, across, up): three pieces.
        let zig = [
            pt(&d, 16.0, 5.0),
            pt(&d, 16.0, 35.0),
            pt(&d, 24.0, 35.0),
            pt(&d, 24.0, 5.0),
        ];
        assert_eq!(d.knife(&[0], &zig).unwrap().len(), 3);
    }

    #[test]
    fn the_blob_brush_paints_a_fill_and_joins_the_fills_in_its_thread() {
        let mut d = doc(&[
            ("red", 10.0, 10.0, 10.0, "#c00"),
            ("blue", 30.0, 10.0, 10.0, "#00c"),
        ]);
        let red = [0xcc, 0, 0];
        let all = |d: &Document| -> Vec<usize> { (0..d.shapes.len()).collect() };
        let stroke = |d: &Document, x0: f64, x1: f64, y: f64| {
            boolean::brush_area(&[pt(d, x0, y), pt(d, x1, y)], 40.0)
        };
        // Clear of everything: a new fill, in the thread asked for.
        let (new, joined) = d
            .blob(&stroke(&d, 10.0, 20.0, 40.0), red, &all(&d))
            .unwrap();
        assert!(!joined);
        assert_eq!(d.shapes.len(), 3);
        assert_eq!(d.shapes[new].color, red);
        assert_eq!(d.shapes[new].params.kind, Some(Kind::Fill));
        // 10 × 4 mm and its round ends.
        let want = 40.0 + std::f64::consts::PI * 4.0;
        assert!((mm2(&d, new) - want).abs() < 2.0, "{}", mm2(&d, new));
        // From the red square across to the blue one, in red: the red
        // square grows (it's the same object), the blue one is untouched.
        let uid = d.shapes[at(&d, "red")].uid;
        let (grown, joined) = d
            .blob(&stroke(&d, 15.0, 35.0, 15.0), red, &all(&d))
            .unwrap();
        assert!(joined);
        assert_eq!(d.shapes.len(), 3, "nothing new");
        assert_eq!(d.shapes[grown].uid, uid);
        assert!(mm2(&d, grown) > 100.0 + 40.0, "{}", mm2(&d, grown));
        assert!((mm2(&d, at(&d, "blue")) - 100.0).abs() < 0.5);
        // Two reds sewn one after the other, and a stroke over both: one
        // shape, the one sewn later, and an object fewer.
        let mut d = doc(&[
            ("red", 10.0, 10.0, 10.0, "#c00"),
            ("red2", 30.0, 10.0, 10.0, "#c00"),
        ]);
        let later = d.shapes[at(&d, "red2")].uid;
        let (one, joined) = d
            .blob(&stroke(&d, 15.0, 35.0, 15.0), red, &all(&d))
            .unwrap();
        assert!(joined);
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(d.shapes[one].uid, later);
        assert!(mm2(&d, one) > 200.0 + 30.0, "{}", mm2(&d, one));
        // A fill in another thread sewn between two reds keeps them apart:
        // joining them would sew one of them on the wrong side of it.
        let mut d = doc(&[
            ("red", 10.0, 10.0, 10.0, "#c00"),
            ("blue", 18.0, 10.0, 10.0, "#00c"),
            ("red2", 26.0, 10.0, 10.0, "#c00"),
        ]);
        let across = boolean::brush_area(&[pt(&d, 12.0, 15.0), pt(&d, 34.0, 15.0)], 40.0);
        let (top, _) = d.blob(&across, red, &all(&d)).unwrap();
        assert_eq!(d.shapes.len(), 3);
        assert!(d.shapes[top].id.starts_with("red2"), "{}", d.shapes[top].id);
        assert!(
            (mm2(&d, at(&d, "red")) - 100.0).abs() < 0.5,
            "the first red as it was"
        );
        // Only among what it's given (the rest is locked, say).
        let mut d = doc(&[("red", 10.0, 10.0, 10.0, "#c00")]);
        let over = boolean::brush_area(&[pt(&d, 12.0, 15.0), pt(&d, 30.0, 15.0)], 40.0);
        let (_, joined) = d.blob(&over, red, &[]).unwrap();
        assert!(!joined);
        assert_eq!(d.shapes.len(), 2);
    }

    #[test]
    fn the_shape_builder_joins_parts_and_leaves_each_shape_the_rest() {
        // Two 20 mm squares, the second 10 mm along and in front.
        let two = || {
            doc(&[
                ("a_fill_a=30", 10.0, 10.0, 20.0, "#c00"),
                ("b", 20.0, 10.0, 20.0, "#00c"),
            ])
        };
        // A drag from a's own part into the overlap: one shape of the two
        // parts, looking like a (where the drag began); b keeps the rest
        // of itself, and is the object it was.
        let mut d = two();
        let (a, b) = (at(&d, "a"), at(&d, "b"));
        let (red, b_uid) = (d.shapes[a].color, d.shapes[b].uid);
        let drag = [pt(&d, 15.0, 20.0), pt(&d, 25.0, 20.0)];
        let out = d.shape_builder(&[a, b], &drag, false).unwrap();
        assert_eq!(d.shapes.len(), 2);
        assert_eq!(out.len(), 2);
        let merged = d.shapes.iter().position(|s| s.uid != b_uid).unwrap();
        assert!((mm2(&d, merged) - 400.0).abs() < 1.0, "{}", mm2(&d, merged));
        assert_eq!(d.shapes[merged].color, red);
        assert_eq!(d.shapes[merged].params.angle, Some(30.0));
        let rest = d.shapes.iter().position(|s| s.uid == b_uid).unwrap();
        assert!((mm2(&d, rest) - 200.0).abs() < 1.0, "{}", mm2(&d, rest));
        assert!(d.shapes[rest].id.starts_with('b'));
        // A click on the overlap: it's a shape of its own, looking like b
        // (in front there), and both squares keep the rest of themselves.
        let mut d = two();
        let out = d
            .shape_builder(&[0, 1], &[pt(&d, 25.0, 20.0)], false)
            .unwrap();
        assert_eq!(d.shapes.len(), 3);
        assert_eq!(out.len(), 3);
        let mut areas: Vec<f64> = (0..3).map(|i| mm2(&d, i)).collect();
        areas.sort_by(f64::total_cmp);
        for a in &areas {
            assert!((a - 200.0).abs() < 1.0, "{areas:?}");
        }
        let blue = [0, 0, 0xcc];
        assert_eq!(d.shapes.iter().filter(|s| s.color == blue).count(), 2);
        // Erasing the overlap: two shapes, each less the overlap.
        let mut d = two();
        d.shape_builder(&[0, 1], &[pt(&d, 25.0, 20.0)], true)
            .unwrap();
        assert_eq!(d.shapes.len(), 2);
        for i in 0..2 {
            assert!((mm2(&d, i) - 200.0).abs() < 1.0);
        }
        // Erasing all of a shape: it goes.
        let mut d = two();
        let all = [pt(&d, 15.0, 20.0), pt(&d, 25.0, 20.0)];
        d.shape_builder(&[0, 1], &all, true).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert!(d.shapes[0].id.starts_with('b'));
        assert!((mm2(&d, 0) - 200.0).abs() < 1.0);
        // Across all three parts: one shape, one object.
        let mut d = two();
        let all = [pt(&d, 15.0, 20.0), pt(&d, 25.0, 20.0), pt(&d, 35.0, 20.0)];
        let out = d.shape_builder(&[0, 1], &all, false).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert_eq!(out.len(), 1);
        assert!((mm2(&d, 0) - 600.0).abs() < 1.0);
        assert_eq!(d.shapes[0].color, red);
        // A shape that pokes a hair out of the one it lies on (0.05 mm
        // here): that hair is no part to be picked out, and a drag over
        // the parts there are leaves nothing of it behind.
        let mut d = doc(&[("a", 10.0, 10.0, 20.0, "#c00")]);
        d.add_drawing(
            &[
                pt(&d, 15.0, 15.0),
                pt(&d, 30.05, 15.0),
                pt(&d, 30.05, 25.0),
                pt(&d, 15.0, 25.0),
            ],
            true,
            [0, 0, 0xcc],
            Kind::Fill,
        )
        .unwrap();
        let (_, f) = d.builder_faces(&[0, 1]);
        assert_eq!(f.len(), 2, "a's own part and the overlap: {f:?}");
        let over = [pt(&d, 12.0, 12.0), pt(&d, 20.0, 20.0)];
        let out = d.shape_builder(&[0, 1], &over, false).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(d.shapes.len(), 1);
        // Off the shapes, or with none given: an error, and no change.
        let mut d = two();
        let before = d.to_svg().unwrap();
        assert!(
            d.shape_builder(&[0, 1], &[pt(&d, 50.0, 50.0)], false)
                .is_err()
        );
        assert!(d.shape_builder(&[], &[pt(&d, 25.0, 20.0)], false).is_err());
        assert_eq!(d.to_svg().unwrap(), before);
        // A shape not among those given is no part of it.
        let mut d = two();
        assert!(d.shape_builder(&[0], &[pt(&d, 25.0, 20.0)], false).is_err());
        assert_eq!(d.shapes.len(), 2, "a alone has one part: nothing to do");
        assert!((mm2(&d, 0) - 400.0).abs() < 1.0 && (mm2(&d, 1) - 400.0).abs() < 1.0);
    }

    #[test]
    fn what_is_made_of_a_shape_in_a_group_is_in_that_group_where_it_was() {
        // A group that moves and scales what's in it, between two loose
        // shapes: `a` and `b` (20 mm squares as drawn, 10 mm as placed,
        // overlapping by half) are in it.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><rect id="first" x="2" y="2" width="5" height="5" fill="#0c0"/><g id="layer"><g id="grp" transform="translate(10 10) scale(0.5)"><rect id="a" x="0" y="0" width="20" height="20" fill="#c00"/><rect id="b" x="10" y="0" width="20" height="20" fill="#00c"/></g></g><rect id="last" x="50" y="50" width="5" height="5" fill="#0c0"/></svg>"##;
        let open = || Document::from_svg(svg, "t", None).unwrap();
        let groups = vec!["layer".to_string(), "grp".to_string()];
        let order = |d: &Document| -> Vec<String> {
            d.shapes
                .iter()
                .map(|s| s.id.split('_').next().unwrap_or_default().to_string())
                .collect()
        };
        // The Knife: a's pieces are in the group, where a was, the size
        // it was.
        let mut d = open();
        assert_eq!(order(&d), ["first", "a", "b", "last"]);
        assert_eq!(d.shapes[1].groups, groups);
        let pieces = d
            .knife(&[1], &[pt(&d, 5.0, 13.0), pt(&d, 25.0, 13.0)])
            .unwrap();
        assert_eq!(pieces, [1, 2]);
        assert_eq!(order(&d), ["first", "a", "a", "b", "last"]);
        let mut areas: Vec<f64> = pieces.iter().map(|&i| mm2(&d, i)).collect();
        areas.sort_by(f64::total_cmp);
        assert!(
            (areas[0] - 30.0).abs() < 0.5 && (areas[1] - 70.0).abs() < 0.5,
            "{areas:?}"
        );
        for &i in &pieces {
            assert_eq!(d.shapes[i].groups, groups);
        }
        // And from the file again.
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(order(&again), ["first", "a", "a", "b", "last"]);
        assert_eq!(again.shapes[1].groups, groups);
        assert!((mm2(&again, 1) + mm2(&again, 2) - 100.0).abs() < 0.5);
        // The Shape Builder: the overlap, as a shape of its own, is in
        // the group beside b (whose look it has).
        let mut d = open();
        d.shape_builder(&[1, 2], &[pt(&d, 17.5, 15.0)], false)
            .unwrap();
        assert_eq!(order(&d), ["first", "a", "b", "b", "last"]);
        for i in 1..=3 {
            assert_eq!(d.shapes[i].groups, groups);
            assert!((mm2(&d, i) - 50.0).abs() < 0.5, "{}", mm2(&d, i));
        }
    }

    #[test]
    fn corners_stay_corners_and_curves_stay_curves_through_a_cut() {
        // A hexagon (which, as six points with nothing to say they're
        // corners, fits a circle nicely) cut across: its pieces are
        // straight-sided, and add up to it.
        let hex: Vec<P> = (0..6)
            .map(|k| {
                let a = (k as f64) * std::f64::consts::FRAC_PI_3 + 0.2;
                P::new(100.0 * a.cos(), 100.0 * a.sin())
            })
            .collect();
        let mut d = Document::empty();
        let i = d.add_drawing(&hex, true, [200, 0, 0], Kind::Fill).unwrap();
        let whole = mm2(&d, i);
        let pieces = d
            .knife(&[i], &[P::new(-150.0, 13.0), P::new(150.0, 13.0)])
            .unwrap();
        assert_eq!(pieces.len(), 2);
        let sum: f64 = pieces.iter().map(|&k| mm2(&d, k)).sum();
        assert!((sum - whole).abs() < whole * 0.001, "{sum} of {whole}");
        for &k in &pieces {
            let path = d.edit_path(k).unwrap();
            assert!(
                path.iter()
                    .flat_map(|sp| &sp.anchors)
                    .all(|a| !a.has_handles()),
                "straight sides: {path:?}"
            );
        }
        // A circle cut across: each piece is an arc (a few smooth points)
        // closed by one straight side, between two corners on the cut.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><circle id="a" cx="30" cy="30" r="20" fill="#c00"/></svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let whole = mm2(&d, 0);
        let y = pt(&d, 0.0, 22.0).y;
        let pieces = d
            .knife(&[0], &[P::new(-400.0, y), P::new(400.0, y)])
            .unwrap();
        assert_eq!(pieces.len(), 2);
        let sum: f64 = pieces.iter().map(|&k| mm2(&d, k)).sum();
        assert!((sum - whole).abs() < whole * 0.005, "{sum} of {whole}");
        for &k in &pieces {
            let path = d.edit_path(k).unwrap();
            assert_eq!(path.len(), 1);
            let a = &path[0].anchors;
            let on: Vec<usize> = (0..a.len())
                .filter(|&j| (a[j].p.y - y).abs() < 0.1)
                .collect();
            assert_eq!(on.len(), 2, "two points on the cut: {a:?}");
            assert!(a.len() <= 8, "and few on the arc: {}", a.len());
            // The side between them is straight: no handle along it.
            let (p, q) = (on[0], on[1]);
            let (from, to) = if (p + 1) % a.len() == q {
                (p, q)
            } else {
                (q, p)
            };
            let straight = (a[from].h_out == a[from].p && a[to].h_in == a[to].p)
                || (a[to].h_out == a[to].p && a[from].h_in == a[from].p);
            assert!(straight, "{a:?}");
        }
    }

    #[test]
    fn round_shapes_join_without_slivers() {
        // Two circles of 10 mm radius, their centres 10 mm apart.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><circle id="a" cx="25" cy="30" r="10" fill="#c00"/><circle id="b" cx="35" cy="30" r="10" fill="#00c"/></svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        let (inputs, f) = d.builder_faces(&[0, 1]);
        assert_eq!(inputs, [0, 1]);
        assert_eq!(f.len(), 3, "each one's crescent, and the lens");
        let drag = [pt(&d, 18.0, 30.0), pt(&d, 30.0, 30.0), pt(&d, 42.0, 30.0)];
        d.shape_builder(&[0, 1], &drag, false).unwrap();
        assert_eq!(d.shapes.len(), 1);
        let (rings, rule) = d.area(0);
        let parts = boolean::parts(&rings, rule);
        assert_eq!(parts.len(), 1, "one piece");
        assert_eq!(parts[0].len(), 1, "with no hole or seam in it");
        // Two discs less their lens: 2πr² − (2r² acos(d/2r) − d/2 √(4r² − d²)).
        let lens = 2.0 * 100.0 * (0.5f64).acos() - 5.0 * (300.0f64).sqrt();
        let want = 2.0 * std::f64::consts::PI * 100.0 - lens;
        assert!(
            (mm2(&d, 0) - want).abs() < want * 0.01,
            "{} for {want}",
            mm2(&d, 0)
        );
    }

    /// A thin line and a dot of a shape of several parts, clear of the
    /// other shapes, are faces like the rest of it. (What's too slight
    /// was taken for a sliver between two edges wherever it lay: such
    /// details couldn't be picked out, a drag over every part there was
    /// left them behind as an object of their own, and Divide lost them.)
    #[test]
    fn a_slight_part_standing_clear_is_a_face() {
        // `a`: a 20 mm square, a line 12 mm by 0.15 mm and a dot 0.6 mm
        // across; `b`: a square over half of a's.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path id="a" d="M10 10H30V30H10Z M45 5h0.15v12h-0.15Z M50 20h0.6v0.6h-0.6Z" fill="#c00"/><rect id="b" x="20" y="10" width="20" height="20" fill="#00c"/></svg>"##;
        let open = || Document::from_svg(svg, "t", None).unwrap();
        let d = open();
        let details = 0.15 * 12.0 + 0.6 * 0.6;
        assert!((mm2(&d, 0) - 400.0 - details).abs() < 0.01, "{}", mm2(&d, 0));
        let (_, f) = d.builder_faces(&[0, 1]);
        assert_eq!(f.len(), 5, "three of the squares, the line and the dot: {f:?}");
        let (line, dot) = (pt(&d, 45.07, 11.0), pt(&d, 50.3, 20.3));
        for p in [line, dot] {
            let at = f.iter().find(|x| x.contains(p)).expect("a face there");
            assert_eq!(at.sources, [0]);
        }
        let squares = [pt(&d, 15.0, 20.0), pt(&d, 25.0, 20.0), pt(&d, 35.0, 20.0)];

        // Every part: one shape, the details in it.
        let mut d = open();
        let all = [&squares[..], &[line, dot]].concat();
        let out = d.shape_builder(&[0, 1], &all, false).unwrap();
        assert_eq!((out.len(), d.shapes.len()), (1, 1));
        assert!((mm2(&d, 0) - 600.0 - details).abs() < 0.05, "{}", mm2(&d, 0));

        // The squares alone: the details are a's still, as they were.
        let mut d = open();
        let out = d.shape_builder(&[0, 1], &squares, false).unwrap();
        assert_eq!((out.len(), d.shapes.len()), (2, 2));
        let (a, new) = (out[0], out[1]);
        assert!((mm2(&d, a) - details).abs() < 0.05, "{}", mm2(&d, a));
        assert!((mm2(&d, new) - 600.0).abs() < 0.05, "{}", mm2(&d, new));

        // One picked out: a shape of its own, in a's thread.
        let mut d = open();
        let out = d.shape_builder(&[0, 1], &[line], false).unwrap();
        assert_eq!((out.len(), d.shapes.len()), (3, 3));
        let new = *out.last().unwrap();
        assert!((mm2(&d, new) - 1.8).abs() < 0.05, "{}", mm2(&d, new));
        assert_eq!(d.shapes[new].color, [0xcc, 0, 0]);

        // Divide: each detail a part like the others, none lost.
        let mut d = open();
        let made = d
            .run_pathfinder(&[vec![0], vec![1]], crate::document::Pathfinder::Divide)
            .unwrap();
        assert_eq!(made.len(), 5);
        let sum: f64 = (0..d.shapes.len()).map(|i| mm2(&d, i)).sum();
        assert!((sum - 600.0 - details).abs() < 0.05, "{sum}");
    }

    /// A thin line lying on a shape is a face where it's seen, found
    /// before the shape's, and the shape is whole under it. (It was taken
    /// for a sliver: no part to pick out, and Divide took it away and
    /// left a slot in the shape under it.)
    #[test]
    fn a_slight_part_lying_on_a_shape_is_a_face_where_its_seen() {
        let square: Vec<Polyline> = vec![vec![
            P::new(0.0, 0.0),
            P::new(200.0, 0.0),
            P::new(200.0, 200.0),
            P::new(0.0, 200.0),
        ]];
        // A line 0.15 mm wide, down from `y0` to `y1` at `x`.
        let line = |x: f64, y0: f64, y1: f64| -> Vec<Polyline> {
            vec![vec![
                P::new(x, y0),
                P::new(x + 1.5, y0),
                P::new(x + 1.5, y1),
                P::new(x, y1),
            ]]
        };
        let sizes = |f: &[Face]| -> Vec<(Vec<usize>, f64, usize)> {
            f.iter()
                .map(|x| (x.sources.clone(), area_of(&x.rings).round(), x.rings.len()))
                .collect()
        };
        // On the square and out past its edge, in front of it: the whole
        // line, not cut at the edge, and the square with no slot in it.
        let f = faces(&[square.clone(), line(100.0, 100.0, 220.0)]);
        assert_eq!(sizes(&f), [(vec![1], 180.0, 1), (vec![0], 40000.0, 1)]);
        assert_eq!(f.iter().position(|x| x.contains(P::new(100.7, 150.0))), Some(0));
        assert_eq!(f.iter().position(|x| x.contains(P::new(50.0, 150.0))), Some(1));
        // Behind the square: what shows of it past the edge.
        let f = faces(&[line(100.0, 100.0, 220.0), square.clone()]);
        assert_eq!(sizes(&f), [(vec![0], 30.0, 1), (vec![1], 40000.0, 1)]);
        // Behind it and along its edge, a hair showing (0.01 mm of its
        // 0.15): that hair is a sliver, and no face.
        let f = faces(&[line(198.6, 50.0, 150.0), square.clone()]);
        assert_eq!(sizes(&f), [(vec![1], 40000.0, 1)]);
        // Across two squares side by side: one face, not one on each.
        let beside: Vec<Polyline> =
            vec![square[0].iter().map(|p| P::new(p.x + 200.0, p.y)).collect()];
        let across: Vec<Polyline> = vec![vec![
            P::new(150.0, 100.0),
            P::new(250.0, 100.0),
            P::new(250.0, 101.5),
            P::new(150.0, 101.5),
        ]];
        let f = faces(&[square.clone(), beside, across]);
        assert_eq!(f.len(), 3);
        assert_eq!(sizes(&f)[0], (vec![2], 150.0, 1));

        // In a design: a 12 mm line (`b`, sewn after) on a 20 mm square.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><rect id="a" x="10" y="10" width="20" height="20" fill="#c00"/><path id="b" d="M15 14h0.15v12h-0.15Z" fill="#00c"/></svg>"##;
        let open = || Document::from_svg(svg, "t", None).unwrap();
        let d = open();
        let on_line = pt(&d, 15.07, 20.0);
        // Divide: the square as it was, and the line on it.
        let mut d = open();
        let made = d
            .run_pathfinder(&[vec![0], vec![1]], crate::document::Pathfinder::Divide)
            .unwrap();
        assert_eq!((made.len(), d.shapes.len()), (2, 2));
        assert!((mm2(&d, 0) - 400.0).abs() < 0.05, "{}", mm2(&d, 0));
        assert_eq!(d.area(0).0.len(), 1, "no slot under the line");
        assert!((mm2(&d, 1) - 1.8).abs() < 0.05, "{}", mm2(&d, 1));
        assert_eq!(d.shapes[1].color, [0, 0, 0xcc]);
        // The Shape Builder: the line can be picked out (here, erased),
        // and the square is whole after.
        let mut d = open();
        d.shape_builder(&[0, 1], &[on_line], true).unwrap();
        assert_eq!(d.shapes.len(), 1);
        assert!((mm2(&d, 0) - 400.0).abs() < 0.05, "{}", mm2(&d, 0));
        assert_eq!(d.shapes[0].color, [0xcc, 0, 0]);
        // A drag over both: one shape, the square's.
        let mut d = open();
        let out = d
            .shape_builder(&[0, 1], &[pt(&d, 25.0, 20.0), on_line], false)
            .unwrap();
        assert_eq!((out.len(), d.shapes.len()), (1, 1));
        assert!((mm2(&d, 0) - 400.0).abs() < 0.05, "{}", mm2(&d, 0));
    }

    /// A point a click on which finds face `k` of `faces`: the middle of
    /// the widest run of it along a line across its box (its centre
    /// needn't be in it), clear of any detail lying on it.
    fn within(faces: &[Face], k: usize) -> Option<P> {
        let f = &faces[k];
        let found = |p: P| faces.iter().position(|x| x.contains(p)) == Some(k);
        let (mut lo, mut hi) = (P::new(f64::MAX, f64::MAX), P::new(f64::MIN, f64::MIN));
        for &p in f.rings.iter().flatten() {
            lo = P::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = P::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        (1..32).find_map(|k| {
            // (The middle first, then out from it.)
            let k = if k % 2 == 0 { 16 + k / 2 } else { 16 - k / 2 };
            let y = lo.y + (hi.y - lo.y) * k as f64 / 32.0;
            let mut best: Option<(f64, f64)> = None;
            let mut run: Option<f64> = None;
            for n in 0..=200 {
                let x = lo.x + (hi.x - lo.x) * n as f64 / 200.0;
                match (found(P::new(x, y)), run) {
                    (true, None) => run = Some(x),
                    (false, Some(from)) => {
                        if best.is_none_or(|(a, b)| x - from > b - a) {
                            best = Some((from, x));
                        }
                        run = None;
                    }
                    _ => {}
                }
            }
            best.map(|(a, b)| P::new((a + b) / 2.0, y))
        })
    }

    /// The Knife, the Blob Brush and the Shape Builder at work on one
    /// design, and the design read back from its file after each: the same
    /// objects, in the same threads, sewn the same way.
    fn tools_hold_on(name: &str, svg: &str) {
        let base = Document::from_svg(svg, name, None).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let fills: Vec<usize> = (0..base.shapes.len())
            .filter(|&i| {
                base.builds(i) && !base.shapes[i].params.locked() && !base.shapes[i].params.hidden()
            })
            .collect();
        let area = |d: &Document, i: usize| -> f64 {
            let (rings, rule) = d.area(i);
            boolean::parts(&rings, rule)
                .iter()
                .map(|p| area_of(p))
                .sum()
        };
        let bounds = |d: &Document, i: usize| -> (P, P) {
            let (rings, _) = d.area(i);
            let (mut lo, mut hi) = (P::new(f64::MAX, f64::MAX), P::new(f64::MIN, f64::MIN));
            for &p in rings.iter().flatten() {
                lo = P::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = P::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            (lo, hi)
        };
        let comes_back = |d: &mut Document, what: &str| {
            let saved = d
                .to_svg()
                .unwrap_or_else(|e| panic!("{name}: {what}: {e:#}"));
            let again = Document::from_svg(&saved, name, None)
                .unwrap_or_else(|e| panic!("{name}: {what}: reopening: {e:#}"));
            assert_eq!(
                again.shapes.len(),
                d.shapes.len(),
                "{name}: {what}: objects"
            );
            for (a, b) in again.shapes.iter().zip(&d.shapes) {
                assert_eq!(a.color, b.color, "{name}: {what}: thread of {}", b.id);
                assert_eq!(
                    a.params.kind, b.params.kind,
                    "{name}: {what}: stitch of {}",
                    b.id
                );
                assert_eq!(a.part, b.part, "{name}: {what}: part of {}", b.id);
            }
            assert!(
                again.plan().stitch_count() > 0 || d.shapes.is_empty(),
                "{name}: {what}: sews"
            );
        };
        let (mut cuts, mut paints, mut builds) = (0, 0, 0);
        for &i in fills.iter().take(8) {
            // A cut across its middle: pieces that add up to it, or (a
            // shape the line doesn't part) nothing at all.
            let mut d = base.clone();
            let (lo, hi) = bounds(&d, i);
            let (whole, y) = (area(&d, i), (lo.y + hi.y) / 2.0 + 0.37);
            let cut = [P::new(lo.x - 40.0, y), P::new(hi.x + 40.0, y)];
            let others = d.shapes.len() - d.with_outlines(&[i]).len();
            match d.knife(&[i], &cut) {
                Ok(pieces) => {
                    assert!(pieces.len() >= 2, "{name}: knife on {i}");
                    assert_eq!(
                        d.shapes.len(),
                        others + pieces.len(),
                        "{name}: knife on {i}"
                    );
                    let sum: f64 = pieces.iter().map(|&k| area(&d, k)).sum();
                    assert!(
                        (sum - whole).abs() < whole * 0.03 + 30.0,
                        "{name}: knife on {i}: {sum} of {whole}"
                    );
                    for &k in &pieces {
                        assert_eq!(d.shapes[k].color, base.shapes[i].color);
                    }
                    cuts += 1;
                }
                Err(_) => assert_eq!(d.shapes.len(), base.shapes.len(), "{name}: knife on {i}"),
            }
            comes_back(&mut d, &format!("knife on {i}"));

            // A dab of its own thread in its middle: it grows (or, where
            // the middle is a hole, there's one fill more).
            let mut d = base.clone();
            let c = P::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
            let region = boolean::brush_area(&[c, P::new(c.x + 25.0, c.y)], 30.0);
            let all: Vec<usize> = (0..d.shapes.len()).collect();
            let n = d.shapes.len();
            let (at, joined) = d
                .blob(&region, base.shapes[i].color, &all)
                .unwrap_or_else(|e| panic!("{name}: blob on {i}: {e:#}"));
            assert!(d.shapes.len() <= n + 1, "{name}: blob on {i}");
            assert_eq!(d.shapes.len() == n + 1, !joined, "{name}: blob on {i}");
            assert_eq!(d.shapes[at].color, base.shapes[i].color);
            paints += 1;
            comes_back(&mut d, &format!("blob on {i}"));
        }
        // Pairs of fills that overlap: the overlap made a shape of its
        // own, then taken away; and the pair made one shape.
        let mut pairs = 0;
        'pairs: for (n, &i) in fills.iter().enumerate() {
            for &j in &fills[n + 1..] {
                let (_, f) = base.builder_faces(&[i, j]);
                let both = f.iter().position(|x| x.sources.len() == 2);
                let Some(p) = both.and_then(|k| within(&f, k)) else {
                    continue;
                };
                let each: Vec<P> = (0..f.len()).filter_map(|k| within(&f, k)).collect();
                for (what, along, erase) in [
                    ("click", vec![p], false),
                    ("erase", vec![p], true),
                    ("all", each, false),
                ] {
                    let mut d = base.clone();
                    let total = area(&d, i) + area(&d, j);
                    let out = d
                        .shape_builder(&[i, j], &along, erase)
                        .unwrap_or_else(|e| panic!("{name}: builder {what} on {i},{j}: {e:#}"));
                    let left: f64 = out.iter().map(|&k| area(&d, k)).sum();
                    assert!(
                        left < total + total * 0.03 + 30.0,
                        "{name}: builder {what} on {i},{j}: {left} of {total}"
                    );
                    // (Every part, if a point was found in each.)
                    if what == "all" && along.len() == f.len() {
                        assert_eq!(out.len(), 1, "{name}: builder all on {i},{j}");
                    }
                    comes_back(&mut d, &format!("builder {what} on {i},{j}"));
                    builds += 1;
                }
                pairs += 1;
                if pairs >= 6 {
                    break 'pairs;
                }
            }
        }
        eprintln!(
            "{name}: {} fills; {cuts} cut, {paints} painted, {builds} built",
            fills.len()
        );
    }

    /// The same of your own designs: every `.svg` in the folder
    /// `ZIGZAG_DESIGNS` names (`cargo test -- --ignored designs_of_your_own`).
    #[test]
    #[ignore]
    fn designs_of_your_own_are_cut_painted_and_built_and_come_back_the_same() {
        let dir = std::env::var("ZIGZAG_DESIGNS").expect("ZIGZAG_DESIGNS: a folder of .svg files");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "svg") {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                tools_hold_on(&name, &std::fs::read_to_string(&path).unwrap());
                seen += 1;
            }
        }
        assert!(seen > 0, "no .svg files in {dir}");
    }

    #[test]
    fn the_tools_hold_on_the_example_badge() {
        tools_hold_on("badge", include_str!("../../examples/badge.svg"));
    }

    #[test]
    fn what_is_made_is_sewn_where_its_shape_was_in_an_order_of_your_own() {
        let three = || {
            let mut d = doc(&[
                ("a", 10.0, 10.0, 20.0, "#c00"),
                ("b_trim_trimbefore=1", 20.0, 10.0, 20.0, "#00c"),
                ("c", 45.0, 45.0, 5.0, "#0c0"),
            ]);
            // Sewn c, b, a: an order that isn't the file's.
            d.shapes.reverse();
            d.sync().unwrap();
            d
        };
        let order = |d: &Document| -> Vec<char> {
            d.shapes
                .iter()
                .map(|s| s.id.chars().next().unwrap())
                .collect()
        };
        // The Knife on b: its pieces where b was, not after a.
        let mut d = three();
        assert_eq!(order(&d), ['c', 'b', 'a']);
        assert_eq!(d.shapes[1].params.trim, Some(true));
        let pieces = d
            .knife(&[1], &[pt(&d, 15.0, 15.0), pt(&d, 45.0, 15.0)])
            .unwrap();
        assert_eq!(pieces, [1, 2]);
        assert_eq!(order(&d), ['c', 'b', 'b', 'a']);
        // The trim after b comes after the last of its pieces, once.
        assert_eq!(d.shapes[1].params.trim, None);
        assert_eq!(d.shapes[2].params.trim, Some(true));
        assert_eq!(d.shapes[1].params.trim_before, Some(true));
        assert_eq!(d.shapes[2].params.trim_before, None);
        // And so it comes back from the file.
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(order(&again), ['c', 'b', 'b', 'a']);
        assert_eq!(again.shapes[2].params.trim, Some(true));
        // The Shape Builder: the overlap of b and a (a in front there, as
        // it's sewn later) is a shape beside a, not at the end of
        // everything; and a's start point, which was a's, isn't its.
        let mut d = three();
        d.shapes[2].params.start = Some(0.25);
        let were: Vec<usize> = d.shapes.iter().map(|s| s.uid).collect();
        d.shape_builder(&[1, 2], &[pt(&d, 25.0, 20.0)], false)
            .unwrap();
        assert_eq!(order(&d), ['c', 'b', 'a', 'a']);
        let new = d
            .shapes
            .iter()
            .position(|s| !were.contains(&s.uid))
            .unwrap();
        assert_eq!(new, 2, "just before the shape it takes after");
        assert_eq!(d.shapes[new].params.start, None);
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(order(&again), ['c', 'b', 'a', 'a']);
        // A click on a shape that stands clear of the others is nothing
        // to do, and says so.
        let mut d = three();
        let before = d.to_svg().unwrap();
        assert!(
            d.shape_builder(&[0, 1, 2], &[pt(&d, 47.0, 47.0)], false)
                .is_err()
        );
        assert_eq!(d.to_svg().unwrap(), before);
    }

    #[test]
    fn trim_before_can_override_a_group_and_roundtrip() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
          <g id="group_trimbefore">
            <path id="first_fill" fill="#123456" d="M10 10 H20 V20 H10 Z"/>
            <path id="second_fill" fill="#123456" d="M30 10 H40 V20 H30 Z"/>
          </g>
        </svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        assert_eq!(d.shapes[0].params.trim_before, Some(true));
        assert_eq!(d.shapes[1].params.trim_before, Some(true));
        d.shapes[0].params.trim_before = d.shapes[0].trim_before_setting(false);
        d.sync().unwrap();
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(again.shapes[0].params.trim_before, Some(false));
        assert_eq!(again.shapes[1].params.trim_before, Some(true));
    }

    #[test]
    fn trim_before_off_only_overrides_an_inherited_cut() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
          <rect id="ungrouped_trimbefore" x="0" y="0" width="10" height="10" fill="#123456"/>
          <g id="outer_trimbefore_stroke.trimbefore=0">
            <rect id="both_trimbefore_stroke.trimbefore" x="15" y="0" width="10" height="10" fill="#123456" stroke="#abcdef"/>
            <g id="inner_trimbefore=0_stroke.trimbefore">
              <rect id="nested_trimbefore_stroke.trimbefore" x="30" y="0" width="10" height="10" fill="#123456" stroke="#abcdef"/>
              <path id="line_trimbefore" d="M45 0 H55" fill="none" stroke="#abcdef"/>
            </g>
          </g>
        </svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        assert_eq!(d.shapes.len(), 6);
        let expected = [None, Some(false), None, None, Some(false), Some(false)];
        for (shape, expected) in d.shapes.iter_mut().zip(expected) {
            shape.params.trim_before = shape.trim_before_setting(false);
            assert_eq!(shape.params.trim_before, expected, "{}", shape.id);
        }
        let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        let again = Document::from_svg(&again.to_svg().unwrap(), "t", None).unwrap();
        // A group may already supply false without an explicit object token.
        for (shape, expected) in again.shapes.iter().zip(expected) {
            assert_ne!(shape.params.trim_before, Some(true), "{}", shape.id);
            let token = if shape.outline
                || shape.inherited_stroke_trim_before().is_some()
                    && shape.part == crate::svg::Part::Stroke
            {
                "stroke.trimbefore=0"
            } else {
                "trimbefore=0"
            };
            let has_off = shape.id.split('_').any(|t| t == token);
            assert_eq!(has_off, expected == Some(false), "{}", shape.id);
        }
    }

    #[test]
    fn a_trim_or_a_stop_turned_off_stays_off() {
        // (They're words in the id, as a stitch type is: each read as a
        // setting, and so no part of the name.)
        let mut d = doc(&[("box", 10.0, 10.0, 20.0, "#c00")]);
        for word in ["trim", "trimbefore", "stop", "spiral"] {
            let set = |d: &mut Document, on: Option<bool>| {
                let p = &mut d.shapes[0].params;
                match word {
                    "trim" => p.trim = on,
                    "trimbefore" => p.trim_before = on,
                    "stop" => p.stop = on,
                    _ => p.spiral = on,
                }
                d.sync().unwrap();
            };
            let is = |d: &Document| {
                let p = &d.shapes[0].params;
                match word {
                    "trim" => p.trim,
                    "trimbefore" => p.trim_before,
                    "stop" => p.stop,
                    _ => p.spiral,
                }
            };
            set(&mut d, Some(true));
            // Saved twice over: said once in the id.
            d.shapes[0].params.angle = Some(10.0);
            d.sync().unwrap();
            assert_eq!(
                d.shapes[0].id.matches(word).count(),
                1,
                "{}",
                d.shapes[0].id
            );
            assert_eq!(crate::svg::name_words(&d.shapes[0].id), ["box"]);
            set(&mut d, None);
            assert_eq!(is(&d), None, "{word}: {}", d.shapes[0].id);
            let again = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
            assert_eq!(is(&again), None, "{word}: {}", again.shapes[0].id);
            d.shapes[0].params.angle = None;
        }
    }

    /// Shapes nearly on top of each other divide at once. (The slivers
    /// between their edges were kept to the end and cut again by every
    /// shape after, each time into more specks: two dozen circles 2 mm
    /// apart took half a minute, sixteen half a millimetre apart twenty
    /// seconds.)
    #[test]
    fn shapes_nearly_on_top_of_each_other_divide_at_once() {
        let circle = |cx: f64| -> Vec<Polyline> {
            vec![
                (0..72)
                    .map(|k| {
                        let a = k as f64 / 72.0 * std::f64::consts::TAU;
                        P::new(cx + 300.0 * a.cos(), 1000.0 + 300.0 * a.sin())
                    })
                    .collect(),
            ]
        };
        for (step, n) in [(20.0, 24), (5.0, 16), (0.5, 12)] {
            let areas: Vec<Vec<Polyline>> =
                (0..n).map(|i| circle(600.0 + step * i as f64)).collect();
            let began = std::time::Instant::now();
            let fs = faces(&areas);
            assert!(
                began.elapsed() < std::time::Duration::from_secs(5),
                "{n} circles {step} apart: {:?}",
                began.elapsed()
            );
            // Every face is one worth having, and together they're the
            // circles' whole area but for the slivers.
            assert!(!fs.is_empty() && fs.iter().all(|f| !slight(&f.rings)));
            let all: Vec<_> = areas.iter().map(|a| (a.clone(), FillRule::EvenOdd)).collect();
            let whole: f64 = boolean::parts(&boolean::union(&all), FillRule::EvenOdd)
                .iter()
                .map(|p| area_of(p))
                .sum();
            let found: f64 = fs.iter().map(|f| area_of(&f.rings)).sum();
            assert!(
                found <= whole + 1.0 && found > 0.9 * whole,
                "{n} circles {step} apart: {found} of {whole}"
            );
        }
    }

    /// A big selection of scattered shapes divides at once. (Each shape
    /// was taken from everything the shapes before it covered, and
    /// joined to it: a thousand circles standing apart took over five
    /// seconds, and two thousand twenty-five.)
    #[test]
    fn scattered_shapes_divide_at_once() {
        let circle = |cx: f64, cy: f64, r: f64| -> Polyline {
            (0..20)
                .map(|k| {
                    let a = k as f64 / 20.0 * std::f64::consts::TAU;
                    P::new(cx + r * a.cos(), cy + r * a.sin())
                })
                .collect()
        };
        let grid = |n: usize, step: f64| -> Vec<Vec<Polyline>> {
            (0..n)
                .map(|i| vec![circle((i % 40) as f64 * step, (i / 40) as f64 * step, 30.0)])
                .collect()
        };
        // Standing apart; overlapping their neighbours; and inside a ring
        // that goes round them all, whose box they're all in.
        let mut ringed = grid(200, 100.0);
        ringed.insert(
            0,
            vec![circle(1950.0, 200.0, 2600.0), circle(1950.0, 200.0, 2500.0)],
        );
        for (name, areas, count) in [
            ("apart", grid(500, 100.0), 500),
            ("overlapping", grid(500, 50.0), 1447),
            ("ringed", ringed, 201),
        ] {
            let began = std::time::Instant::now();
            let fs = faces(&areas);
            assert!(
                began.elapsed() < std::time::Duration::from_secs(10),
                "{name}: {:?}",
                began.elapsed()
            );
            assert_eq!(fs.len(), count, "{name}");
            let all: Vec<_> = areas.iter().map(|a| (a.clone(), FillRule::EvenOdd)).collect();
            let whole: f64 = boolean::parts(&boolean::union(&all), FillRule::EvenOdd)
                .iter()
                .map(|p| area_of(p))
                .sum();
            let found: f64 = fs.iter().map(|f| area_of(&f.rings)).sum();
            assert!(
                found <= whole + 1.0 && found > 0.99 * whole,
                "{name}: {found} of {whole}"
            );
        }
    }
}
