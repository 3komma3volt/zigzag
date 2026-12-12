//! Layout edits: move, scale, rotate, mirror, duplicate and copy/paste.
//!
//! Every edit is written into the SVG as a `transform` on the element itself,
//! so the file stays clean artwork that Illustrator opens as you'd expect.

use super::{Document, xml_escape};
use crate::geom::{Affine, IDENTITY, P, affine_apply, affine_inv, affine_mul, translation};
use crate::params::Kind;
use crate::svg::{self, Geometry, PX_TO_UNITS, Part};
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Copied groups, rebuilt on paste: each node holds fragments and subgroups
/// in first-seen order.
#[derive(Default)]
struct GroupTree {
    id: String,
    items: Vec<TreeItem>,
}

enum TreeItem {
    Fragment(usize),
    Group(GroupTree),
}

impl GroupTree {
    fn insert(&mut self, chain: &[String], k: usize) {
        let Some((first, rest)) = chain.split_first() else {
            self.items.push(TreeItem::Fragment(k));
            return;
        };
        let pos = self
            .items
            .iter()
            .position(|it| matches!(it, TreeItem::Group(g) if &g.id == first));
        let pos = pos.unwrap_or_else(|| {
            self.items.push(TreeItem::Group(GroupTree {
                id: first.clone(),
                items: Vec::new(),
            }));
            self.items.len() - 1
        });
        if let TreeItem::Group(g) = &mut self.items[pos] {
            g.insert(rest, k);
        }
    }

    /// Write the groups and what's in them; `names` are the copied groups'
    /// names, which the new groups keep.
    fn emit(
        &self,
        pieces: &[String],
        used: &mut HashSet<String>,
        names: &HashMap<String, String>,
        out: &mut String,
    ) {
        for it in &self.items {
            match it {
                TreeItem::Fragment(k) => out.push_str(&pieces[*k]),
                TreeItem::Group(g) => {
                    // Same name, no settings (the objects carry their own).
                    let words = svg::name_words(&g.id);
                    let base = if words.is_empty() {
                        "group".to_string()
                    } else {
                        words.join("_")
                    };
                    let mut k = 2;
                    let mut id = format!("{base}_#{k}");
                    while used.contains(&id) {
                        k += 1;
                        id = format!("{base}_#{k}");
                    }
                    used.insert(id.clone());
                    match names.get(&g.id) {
                        Some(name) => out.push_str(&format!(
                            "<g id=\"{}\" {}=\"{}\">\n",
                            xml_escape(&id),
                            super::GROUP_NAME_ATTR,
                            xml_escape(name)
                        )),
                        None => out.push_str(&format!("<g id=\"{}\">\n", xml_escape(&id))),
                    }
                    g.emit(pieces, used, names, out);
                    out.push_str("</g>\n");
                }
            }
        }
    }
}

/// A copied element, ready to paste into this or another document.
#[derive(Clone, Debug)]
pub struct Fragment {
    pub id: String,
    xml: String,
    /// Where the id's value sits in `xml`.
    id_range: Range<usize>,
    /// The element's parent coordinate system → px.
    parent_px: Affine,
    /// The source document's hoop offset (px are relative to it).
    offset: P,
    /// The object's name (it may come from a parent group that isn't copied).
    label: String,
    /// Groups it sits in that were copied whole, outermost first; pasting
    /// rebuilds them so a copied group stays a group.
    groups: Vec<String>,
    /// Those groups' names (see `Document::group_name`), so they go with
    /// them into whichever document they're pasted in.
    group_names: HashMap<String, String>,
    /// For text on a path or an arc: the id of its baseline, the path
    /// that `xml` then begins with. Pasted, it's given one of its own.
    arc: Option<String>,
    /// The pictures its photos are of, by the ids they have in the
    /// document it was copied from: pasted into another, they go with it
    /// (or are the same pictures, if that one has them already).
    pictures: Vec<(String, super::references::ReferenceSource)>,
}

impl Fragment {
    /// Whether it's one element of its own: not in a group that was copied
    /// whole, and not text with its baseline. (Such a one can be put into a
    /// group as it is, see `Document::regroup`.)
    pub fn alone(&self) -> bool {
        self.groups.is_empty() && self.arc.is_none()
    }
}

pub(super) fn fmt_matrix(m: Affine) -> String {
    let f = |v: f64| {
        let s = format!("{:.6}", v);
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if s == "-0" {
            "0".to_string()
        } else {
            s.to_string()
        }
    };
    format!(
        "matrix({} {} {} {} {} {})",
        f(m[0]),
        f(m[1]),
        f(m[2]),
        f(m[3]),
        f(m[4]),
        f(m[5])
    )
}

pub(super) fn parse_transform(v: &str) -> Affine {
    match v.parse::<svgtypes::Transform>() {
        Ok(t) => [t.a, t.b, t.c, t.d, t.e, t.f],
        Err(_) => IDENTITY,
    }
}

/// Fill angle after the linear part of `m`, normalized to (-90, 90].
/// Move a shape's points by `m`; a stroke's width scales with it.
fn transform_geometry(g: &mut Geometry, m: Affine) {
    let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
    match g {
        Geometry::Fill { rings, .. } => rings
            .iter_mut()
            .flatten()
            .for_each(|p| *p = affine_apply(m, *p)),
        Geometry::Stroke { lines, width } => {
            lines
                .iter_mut()
                .flat_map(|(l, _)| l)
                .for_each(|p| *p = affine_apply(m, *p));
            *width *= scale;
        }
    }
}

fn turned_angle(deg: f64, m: Affine) -> f64 {
    let (s, c) = deg.to_radians().sin_cos();
    let d = affine_apply([m[0], m[1], m[2], m[3], 0.0, 0.0], P::new(c, s));
    let mut a = d.y.atan2(d.x).to_degrees();
    while a > 90.0 {
        a -= 180.0;
    }
    while a <= -90.0 {
        a += 180.0;
    }
    (a * 10.0).round() / 10.0
}

impl Document {
    /// px → design units (0.1 mm, hoop-centered).
    fn px_to_units(&self) -> Affine {
        [
            PX_TO_UNITS,
            0.0,
            0.0,
            PX_TO_UNITS,
            -self.offset.x,
            -self.offset.y,
        ]
    }

    /// Absolute px transform of each element's parent, measured with probe
    /// paths inserted next to the elements (so usvg resolves everything).
    /// `by_id`: the elements of `self.xml`, parsed ([`super::elements_by_id`]).
    pub(super) fn parent_transforms(
        &self,
        by_id: &HashMap<&str, roxmltree::Node>,
        ids: &[String],
    ) -> Result<HashMap<String, Affine>> {
        let mut inserts = Vec::with_capacity(ids.len());
        for (k, id) in ids.iter().enumerate() {
            let n = by_id
                .get(id.as_str())
                .ok_or_else(|| anyhow!("element {id} not found"))?;
            let at = n.range().start;
            inserts.push((
                at..at,
                format!(r#"<path id="tl-probe-{k}" d="M0 0 L1 0 L0 1 Z" fill="black"/>"#),
            ));
        }
        let probe = super::apply_edits(&self.xml, inserts);
        let tree = svg::parse_tree(probe.as_bytes())?;
        let mut out = HashMap::with_capacity(ids.len());
        for (k, id) in ids.iter().enumerate() {
            let node = tree
                .node_by_id(&format!("tl-probe-{k}"))
                .ok_or_else(|| anyhow!("{id} isn't drawn (hidden?)"))?;
            let t = node.abs_transform();
            out.insert(
                id.clone(),
                [
                    t.sx as f64,
                    t.ky as f64,
                    t.kx as f64,
                    t.sy as f64,
                    t.tx as f64,
                    t.ty as f64,
                ],
            );
        }
        Ok(out)
    }

    pub(super) fn element_ids(&self, indices: &[usize]) -> Vec<String> {
        let mut seen = HashSet::new();
        indices
            .iter()
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.id.clone())
            .filter(|id| seen.insert(id.clone()))
            .collect()
    }

    /// Transform shapes by `m` (in design units). Fill angles turn with them.
    /// Both parts of an element (fill and outline) move together.
    pub fn transform(&mut self, indices: &[usize], m: Affine) -> Result<()> {
        if m == IDENTITY || indices.is_empty() {
            return Ok(());
        }
        affine_inv(m).ok_or_else(|| anyhow!("that would flatten the object to nothing"))?;
        let uids: HashSet<usize> = indices
            .iter()
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.sync()?;
        let idx: Vec<usize> = self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| uids.contains(&s.uid))
            .map(|(i, _)| i)
            .collect();
        let ids = self.element_ids(&idx);
        let affected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        // The whole design moved: hand-drawn thread routes go with it. (One
        // object moved alone keeps its route where it is, its ends following.)
        let whole = self.shapes.iter().all(|s| affected.contains(s.id.as_str()));
        // Every part of a moved element turns its fill angle.
        let angles: Vec<(usize, f64)> = self
            .shapes
            .iter()
            .filter(|s| affected.contains(s.id.as_str()))
            .filter(|s| {
                matches!(s.geometry, Geometry::Fill { .. })
                    && s.params.kind.unwrap_or(Kind::Fill) == Kind::Fill
            })
            .map(|s| (s.uid, s.params.fill_angle()))
            .collect();
        // A satin moved off an open line is on its left or right (see
        // `Params::satin_position`): mirrored, the line runs the other way,
        // so the side it keeps is the other number. (A closed line's is
        // inside or out, which a mirror doesn't change.)
        let flipped: HashSet<usize> = if m[0] * m[3] - m[1] * m[2] < 0.0 {
            self.shapes
                .iter()
                .filter(|s| affected.contains(s.id.as_str()) && s.params.satin_position.is_some())
                .filter(|s| matches!(&s.geometry, Geometry::Stroke { lines, .. } if lines.iter().any(|(_, c)| !c)))
                .map(|s| s.uid)
                .collect()
        } else {
            HashSet::new()
        };
        // A direction line drawn across a fill turns and stretches with it.
        // (It's kept from the element's own origin, which moves with it:
        // only the turn and the stretch are the line's to follow.)
        let lines: Vec<(usize, Vec<crate::params::LinePoint>)> = self
            .shapes
            .iter()
            .filter(|s| affected.contains(s.id.as_str()))
            .filter_map(|s| Some((s.uid, s.params.guide.clone()?)))
            .collect();
        // A path with live corners that's stretched (scaled unevenly) keeps
        // its corners round, as a rounded rectangle does in Illustrator and
        // VectorCraft: once its element is stretched like any other, its
        // outline's corners are cut again (below), rather than left as the
        // squashed rounds the stretch made of them.
        let stretched = self.stretched_corners(&idx, m);
        let u = self.px_to_units();
        let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
        let by_id = super::elements_by_id(&doc);
        let parents = self.parent_transforms(&by_id, &ids)?;
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for id in &ids {
            let n = by_id[id.as_str()];
            let up = affine_mul(u, parents[id]);
            let w = affine_mul(
                affine_inv(up).ok_or_else(|| anyhow!("{id} has a degenerate transform"))?,
                affine_mul(m, up),
            );
            match n.attributes().find(|a| a.name() == "transform") {
                Some(a) => edits.push((
                    a.range_value(),
                    fmt_matrix(affine_mul(w, parse_transform(a.value()))),
                )),
                None => {
                    let at = n.range().start
                        + 1
                        + n.tag_name().name().len()
                        + super::root_prefix_len(&self.xml, n.range().start);
                    edits.push((at..at, format!(" transform=\"{}\"", fmt_matrix(w))));
                }
            }
        }
        drop(by_id);
        drop(doc);
        self.xml = super::apply_edits(&self.xml, edits);
        let map = self.uid_map(&HashMap::new());
        self.import(&map)?;
        let angles: HashMap<usize, f64> = angles.into_iter().collect();
        for s in &mut self.shapes {
            // A hand-drawn thread route is in mm from the hoop centre: it
            // follows the design, rounded to 0.1 mm as `set_object` writes it.
            // (A point's handles are reaches from it: turned and scaled, not moved.)
            if let (true, Some(via)) = (whole, s.params.via.as_mut()) {
                let mm = |m: [f64; 6], (x, y): (f64, f64)| {
                    let q = affine_apply(m, P::new(x * 10.0, y * 10.0));
                    (q.x.round() / 10.0, q.y.round() / 10.0)
                };
                let turn = [m[0], m[1], m[2], m[3], 0.0, 0.0];
                for p in via.iter_mut() {
                    (p.x, p.y) = mm(m, (p.x, p.y));
                    p.h_in = mm(turn, p.h_in);
                    p.h_out = mm(turn, p.h_out);
                }
            }
            if flipped.contains(&s.uid) {
                s.params.satin_position = s.params.satin_position.map(|v| 100.0 - v);
            }
            if let Some(&a) = angles.get(&s.uid) {
                let b = turned_angle(a, m);
                if (b - a).abs() > 0.05 {
                    s.params.angle = Some(b);
                }
            }
        }
        for (uid, line) in lines {
            if let Some(s) = self.shapes.iter_mut().find(|s| s.uid == uid) {
                let turn = [m[0], m[1], m[2], m[3], 0.0, 0.0];
                let round = |v: f64| (v * 100.0).round() / 100.0;
                let turned = |(x, y): (f64, f64)| {
                    let q = affine_apply(turn, P::new(x, y));
                    (round(q.x), round(q.y))
                };
                s.params.guide = Some(
                    line.iter()
                        .map(|q| {
                            let (x, y) = turned((q.x, q.y));
                            crate::params::LinePoint {
                                x,
                                y,
                                h_in: turned(q.h_in),
                                h_out: turned(q.h_out),
                            }
                        })
                        .collect(),
                );
            }
        }
        // Stitches edited by hand turn and stretch with their object (they're
        // kept from its origin, as a direction line is). Live BX lettering is
        // already laid out with the text element's new `abs_transform()` by
        // `import()` above, so only transform stored stitches when the shape is
        // not live BX lettering (hand-edited shapes, or BX text whose font is
        // not installed locally).
        if (m[0], m[1], m[2], m[3]) != (1.0, 0.0, 0.0, 1.0) {
            let live_bx: Vec<bool> = (0..self.shapes.len())
                .map(|i| {
                    affected.contains(self.shapes[i].id.as_str())
                        && self.shapes[i].stitches.is_some()
                        && self.is_lettering(i)
                        && self
                            .lettering(i)
                            .is_some_and(|t| crate::formats::bx::is_stitch_font(&t.font))
                })
                .collect();
            for (i, s) in self.shapes.iter_mut().enumerate() {
                if affected.contains(s.id.as_str())
                    && !live_bx[i]
                    && let Some(edited) = &s.stitches
                {
                    s.stitches = edited.turned([m[0], m[1], m[2], m[3]]);
                }
            }
        }
        for (uid, live) in stretched {
            if let Some(i) = self.shapes.iter().position(|s| s.uid == uid) {
                self.set_live_corners(i, &live)?;
            }
        }
        // Lettering scaled: its new size in its settings (its letter height
        // what it's drawn at), not its transform.
        for uid in uids {
            if let Some(i) = self.shapes.iter().position(|s| s.uid == uid) {
                self.fold_lettering_scale(i)?;
            }
        }
        Ok(())
    }

    /// Move geometry only (no SVG edit): a cheap live preview while dragging.
    pub fn preview_transform(&mut self, indices: &[usize], m: Affine) {
        let ids: HashSet<String> = self.element_ids(indices).into_iter().collect();
        for s in self.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            transform_geometry(&mut s.geometry, m);
            if let Some(g) = &mut s.satin_guides {
                g.transform(m);
            }
        }
    }

    /// [`Self::preview_transform`] for a gesture in progress, frame after
    /// frame: the moved shapes' geometry is taken from `base` (the document
    /// as it was when the gesture began) and transformed by `m`; nothing
    /// else is touched or cloned. `self` must be `base` as left by an
    /// earlier call (or `base` itself); otherwise it becomes one.
    pub fn preview_transform_from(&mut self, base: &Document, indices: &[usize], m: Affine) {
        let same = self.shapes.len() == base.shapes.len()
            && self
                .shapes
                .iter()
                .zip(&base.shapes)
                .all(|(a, b)| a.uid == b.uid && a.id == b.id);
        if !same {
            *self = base.clone();
            self.preview_transform(indices, m);
            return;
        }
        let ids: HashSet<String> = base.element_ids(indices).into_iter().collect();
        let parts = base
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| ids.contains(&s.id).then_some(i));
        self.preview_parts_from(base, parts, m);
    }

    /// Like preview_transform_from, with the complete list of moving
    /// parts (including outlines) already resolved when the drag began.
    pub(crate) fn preview_parts_from(
        &mut self,
        base: &Document,
        parts: impl IntoIterator<Item = usize>,
        m: Affine,
    ) {
        for i in parts {
            let s = &mut self.shapes[i];
            let b = &base.shapes[i];
            s.geometry.clone_from(&b.geometry);
            s.satin_guides.clone_from(&b.satin_guides);
            transform_geometry(&mut s.geometry, m);
            if let Some(g) = &mut s.satin_guides {
                g.transform(m);
            }
        }
    }

    /// Copy elements (with everything needed to paste them elsewhere).
    pub fn copy(&mut self, indices: &[usize]) -> Result<Vec<Fragment>> {
        let uids: HashSet<usize> = indices
            .iter()
            .filter_map(|&i| self.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.sync()?;
        let idx: Vec<usize> = self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| uids.contains(&s.uid))
            .map(|(i, _)| i)
            .collect();
        let ids = self.element_ids(&idx);
        let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
        let by_id = super::elements_by_id(&doc);
        let parents = self.parent_transforms(&by_id, &ids)?;
        // Groups every member of which is being copied.
        let picked: HashSet<usize> = idx.iter().copied().collect();
        let whole = |g: &String| {
            self.shapes
                .iter()
                .enumerate()
                .filter(|(_, s)| s.groups.contains(g))
                .all(|(i, _)| picked.contains(&i))
        };
        let pictures = super::references::photo_pictures(&doc, &self.references);
        let mut out = Vec::new();
        for id in ids {
            let n = by_id[id.as_str()];
            let r = n.range();
            let a = n
                .attributes()
                .find(|a| a.name() == "id")
                .expect("has id")
                .range_value();
            // Text on a path or an arc: its baseline, the path just before
            // it, goes with it. (Left behind, the copy would be on the
            // original's: not text on a path to edit, and moved with it.)
            let arc = (n.tag_name().name() == "text")
                .then(|| n.prev_sibling_element())
                .flatten()
                .filter(|p| p.tag_name().name() == "path")
                .and_then(|p| {
                    let id = p.attribute("id").filter(|i| i.starts_with("tl-arc-"))?;
                    Some((id.to_string(), p.range().start))
                });
            let start = arc.as_ref().map_or(r.start, |a| a.1);
            let xml = &self.xml[start..r.end];
            out.push(Fragment {
                pictures: super::references::pictures_in(xml)
                    .into_iter()
                    .filter_map(|p| Some((p.clone(), pictures.get(&p)?.clone())))
                    .collect(),
                xml: xml.to_string(),
                id_range: a.start - start..a.end - start,
                arc: arc.map(|a| a.0),
                parent_px: parents[&id],
                offset: self.offset,
                label: self
                    .shapes
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.label.clone())
                    .unwrap_or_default(),
                groups: self
                    .shapes
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.groups.iter().filter(|g| whole(g)).cloned().collect())
                    .unwrap_or_default(),
                group_names: self
                    .shapes
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| {
                        s.groups
                            .iter()
                            .filter(|g| whole(g))
                            .filter_map(|g| Some((g.clone(), self.group_names.get(g)?.clone())))
                            .collect()
                    })
                    .unwrap_or_default(),
                id,
            });
        }
        Ok(out)
    }

    /// Copied elements as a standalone SVG for the system clipboard. Other
    /// apps can paste it, and without text there the OS sends no paste.
    pub fn fragments_svg(&self, fragments: &[Fragment]) -> String {
        use std::fmt::Write;
        let mut ns = String::new();
        if let Ok(doc) = crate::svg::parse_xml(&self.xml) {
            for n in doc.root_element().namespaces() {
                match n.name() {
                    Some("xml") => {}
                    Some(p) => _ = write!(ns, " xmlns:{p}=\"{}\"", n.uri()),
                    None => _ = write!(ns, " xmlns=\"{}\"", n.uri()),
                }
            }
        }
        if !ns.contains(" xmlns=") {
            ns.insert_str(0, " xmlns=\"http://www.w3.org/2000/svg\"");
        }
        let mut out = format!("<svg{ns}>\n");
        for f in fragments {
            let _ = writeln!(
                out,
                "<g transform=\"{}\">{}</g>",
                fmt_matrix(f.parent_px),
                f.xml
            );
        }
        out.push_str("</svg>\n");
        out
    }

    /// Paste copied elements, shifted by `offset` (design units). They sew
    /// last. Returns the new shapes' indices.
    pub fn paste(&mut self, fragments: &[Fragment], offset: P) -> Result<Vec<usize>> {
        if fragments.is_empty() {
            return Ok(Vec::new());
        }
        self.sync()?;
        let r_inv = affine_inv(self.root_transform()?)
            .ok_or_else(|| anyhow!("document root transform isn't invertible"))?;
        let mut used: HashSet<String> = {
            let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
            doc.descendants()
                .filter_map(|n| n.attribute("id").map(str::to_string))
                .collect()
        };
        // Rebuild copied groups: fragments nest under fresh group ids, in
        // the order their groups first appear.
        let mut tree = GroupTree::default();
        for (k, f) in fragments.iter().enumerate() {
            tree.insert(&f.groups, k);
        }
        // Their photos' pictures: the ones this document has already, or
        // brought in with them, each by the id it has here.
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut brought: Vec<(String, super::references::ReferenceSource)> = Vec::new();
        let mut pictures = String::new();
        for f in fragments {
            for (was, source) in &f.pictures {
                if renamed.contains_key(was) {
                    continue;
                }
                if let Some((id, _)) = brought.iter().find(|(_, s)| {
                    std::sync::Arc::ptr_eq(&s.source, &source.source) || *s.source == *source.source
                }) {
                    renamed.insert(was.clone(), id.clone());
                    continue;
                }
                let (id, tag) = self.photo_picture_for(source.clone())?;
                pictures.push_str(&tag.unwrap_or_default());
                brought.push((id.clone(), source.clone()));
                used.insert(id.clone());
                renamed.insert(was.clone(), id);
            }
        }
        let mut pieces: Vec<String> = Vec::with_capacity(fragments.len());
        for f in fragments {
            let mut base =
                f.id.rsplit_once("_#")
                    .map(|(b, _)| b)
                    .unwrap_or(&f.id)
                    .to_string();
            if svg::name_words(&base).is_empty() {
                // Named by a parent group: carry the name over with the settings.
                let decoded = crate::params::decode_illustrator_id(&base);
                let mut parts = svg::name_words(&f.label);
                parts.extend(
                    decoded
                        .split('_')
                        .filter(|t| crate::params::is_param_token(t))
                        .map(str::to_string),
                );
                if !parts.is_empty() {
                    base = parts.join("_");
                }
            }
            let mut k = 2;
            let mut new_id = format!("{base}_#{k}");
            while used.contains(&new_id) {
                k += 1;
                new_id = format!("{base}_#{k}");
            }
            used.insert(new_id.clone());
            let mut x = f.xml.clone();
            x.replace_range(f.id_range.clone(), &xml_escape(&new_id));
            if !renamed.is_empty() {
                x = super::references::rename_pictures(&x, &renamed);
            }
            if let Some(arc) = &f.arc {
                // (Its own baseline, by a name nothing here has.)
                let fresh = loop {
                    self.next_group += 1;
                    let id = format!("tl-arc-{}", self.next_group);
                    if used.insert(id.clone()) {
                        break id;
                    }
                };
                x = x
                    .replace(&format!("\"{arc}\""), &format!("\"{fresh}\""))
                    .replace(&format!("\"#{arc}\""), &format!("\"#{fresh}\""));
            }
            self.next_group += 1;
            // Same place on the hoop as the original, plus `offset`.
            let d = offset + self.offset - f.offset;
            let shift = translation(P::new(d.x / PX_TO_UNITS, d.y / PX_TO_UNITS));
            let g = affine_mul(r_inv, affine_mul(shift, f.parent_px));
            pieces.push(format!(
                "<g id=\"tl-paste-{}\" transform=\"{}\">{x}</g>\n",
                self.next_group,
                fmt_matrix(g)
            ));
        }
        let mut body = String::new();
        // (The names came with the copies: from this document or another.)
        let names: HashMap<String, String> = fragments
            .iter()
            .flat_map(|f| f.group_names.iter().map(|(g, n)| (g.clone(), n.clone())))
            .collect();
        tree.emit(&pieces, &mut used, &names, &mut body);
        body.insert_str(0, &pictures);
        let close = self
            .xml
            .rfind("</svg>")
            .ok_or_else(|| anyhow!("document has no closing </svg>"))?;
        self.xml.insert_str(close, &body);
        let before: HashSet<(String, Part)> =
            self.shapes.iter().map(|s| (s.id.clone(), s.part)).collect();
        let (xml, _) = super::prepare_ids(&self.xml, &mut self.next_group)?;
        self.xml = xml;
        let map = self.uid_map(&HashMap::new());
        self.import(&map)?;
        Ok(self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| !before.contains(&(s.id.clone(), s.part)))
            .map(|(i, _)| i)
            .collect())
    }

    /// Duplicate shapes, offset by `offset`. Returns the copies' indices.
    pub fn duplicate(&mut self, indices: &[usize], offset: P) -> Result<Vec<usize>> {
        let frags = self.copy(indices)?;
        self.paste(&frags, offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{rotate_about, scale_about};

    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
      <g transform="translate(5 5)">
        <rect id="box_fill_a=30" x="0" y="0" width="20" height="10" fill="#123456"/>
      </g>
      <circle id="dot" cx="45" cy="25" r="5" fill="#ff0000" stroke="#000" stroke-width="1"/>
    </svg>"##;

    fn bounds(d: &Document, i: usize) -> crate::geom::Bounds {
        svg::shapes_bounds(&d.shapes[i..=i])
    }

    fn reopen(d: &Document) -> Document {
        let mut e = Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        e.offset = d.offset;
        let m = HashMap::new();
        e.import(&m).unwrap();
        e
    }

    #[test]
    fn a_fills_direction_line_moves_scales_and_turns_with_it() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        use crate::params::LinePoint;
        d.shapes[0].params.guide = Some(vec![
            LinePoint::corner(0.0, 0.0),
            LinePoint { x: 5.0, y: 2.0, h_in: (-2.0, 0.0), h_out: (2.0, 0.0) },
            LinePoint::corner(10.0, 0.0),
        ]);
        // (Its points and their handles, each as a place on the canvas.)
        let at = |d: &Document| -> Vec<P> {
            crate::design::fill_line_path(&d.shapes[0])
                .unwrap()
                .anchors
                .iter()
                .flat_map(|a| [a.p, a.h_in, a.h_out])
                .collect()
        };
        let before = at(&d);
        assert_eq!(before.len(), 9);

        d.transform(&[0], translation(P::new(30.0, -20.0))).unwrap();
        for (a, b) in before.iter().zip(at(&d)) {
            assert!((b - (*a + P::new(30.0, -20.0))).len() < 0.01, "moved with it");
        }

        let c = bounds(&d, 0).center();
        let m = affine_mul(rotate_about(c, 90.0), scale_about(c, 2.0, 2.0));
        let was = at(&d);
        d.transform(&[0], m).unwrap();
        for (a, b) in was.iter().zip(at(&d)) {
            assert!((b - affine_apply(m, *a)).len() < 0.2, "{b:?} vs {a:?}");
        }

        let e = reopen(&d);
        for (a, b) in at(&d).iter().zip(at(&e)) {
            assert!((b - *a).len() < 0.2, "saved with the fill: {b:?} vs {a:?}");
        }
        // The rows follow the curve between its points, not their chords.
        let line = crate::design::fill_line(&e.shapes[0]).unwrap();
        assert!(line.len() > 3, "{}", line.len());
    }

    #[test]
    fn move_scale_rotate_persist_in_svg() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let b0 = bounds(&d, 0);
        d.transform(&[0], translation(P::new(30.0, -20.0))).unwrap();
        let b1 = bounds(&d, 0);
        assert!(
            (b1.min.x - b0.min.x - 30.0).abs() < 0.01 && (b1.min.y - b0.min.y + 20.0).abs() < 0.01
        );
        assert_eq!(
            d.shapes[0].params.angle,
            Some(30.0),
            "moving keeps the angle"
        );

        d.transform(&[0], scale_about(b1.center(), 2.0, 2.0))
            .unwrap();
        let b2 = bounds(&d, 0);
        assert!(
            (b2.width() - 2.0 * b1.width()).abs() < 0.05,
            "{} vs {}",
            b2.width(),
            b1.width()
        );

        d.transform(&[0], rotate_about(b2.center(), 90.0)).unwrap();
        let b3 = bounds(&d, 0);
        assert!((b3.width() - b2.height()).abs() < 0.05 && (b3.height() - b2.width()).abs() < 0.05);
        assert_eq!(
            d.shapes[0].params.angle,
            Some(-60.0),
            "fill angle turns with the object (30° + 90°)"
        );

        let e = reopen(&d);
        let be = bounds(&e, 0);
        assert!(
            (be.center().x - b3.center().x).abs() < 0.05 && (be.width() - b3.width()).abs() < 0.05,
            "saved in the SVG"
        );
        assert_eq!(e.shapes[0].params.angle, Some(-60.0));
        assert!(
            d.to_svg().unwrap().contains("transform=\"translate(5 5)\""),
            "parent group untouched"
        );
    }

    #[test]
    fn drawn_paths_become_objects() {
        let mut d = Document::empty();
        let tri = [P::new(0.0, 0.0), P::new(100.0, 0.0), P::new(50.0, 80.0)];
        let i = d.add_drawing(&tri, true, [9, 9, 9], Kind::Fill).unwrap();
        let b = bounds(&d, i);
        assert!((b.width() - 100.0).abs() < 0.5 && (b.height() - 80.0).abs() < 0.5);
        assert_eq!(d.shapes[i].params.kind, Some(Kind::Fill));
        let j = d
            .add_drawing(&tri[..2], false, [9, 9, 9], Kind::Manual)
            .unwrap();
        assert_eq!(d.shapes[j].params.kind, Some(Kind::Manual));
        assert!(matches!(d.shapes[j].geometry, Geometry::Stroke { .. }));
        assert_eq!(
            svg::display_names(&d.shapes),
            vec!["drawing 1", "drawing 2"]
        );
    }

    #[test]
    fn mirror_and_parts_move_together() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let dot: Vec<usize> = (0..d.shapes.len())
            .filter(|&i| d.shapes[i].id == "dot")
            .collect();
        assert_eq!(dot.len(), 2, "fill + stroke");
        let c = bounds(&d, dot[0]).center();
        d.transform(&dot[..1], translation(P::new(-50.0, 0.0)))
            .unwrap();
        assert!(
            (bounds(&d, dot[1]).center().x - (c.x - 50.0)).abs() < 0.05,
            "outline follows its fill"
        );
        let w0 = match d.shapes[dot[1]].geometry {
            Geometry::Stroke { width, .. } => width,
            _ => 0.0,
        };
        d.transform(&dot[..1], scale_about(P::new(0.0, 0.0), -1.0, 1.0))
            .unwrap();
        assert!(
            (bounds(&d, dot[0]).center().x - (50.0 - c.x)).abs() < 0.05,
            "mirrored across the hoop center"
        );
        let w1 = match d.shapes[dot[1]].geometry {
            Geometry::Stroke { width, .. } => width,
            _ => 0.0,
        };
        assert!((w0 - w1).abs() < 1e-6);
    }

    #[test]
    fn a_mirrored_line_keeps_its_satin_on_the_mirrored_side() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
            <path id="top_satin_pos=80" d="M5 10 L55 10" fill="none" stroke="#000" stroke-width="2"/>
            <circle id="ring_satin_pos=80" cx="30" cy="28" r="8" fill="none" stroke="#000" stroke-width="2"/>
        </svg>"##;
        let mut d = Document::from_svg(svg, "t", None).unwrap();
        d.transform(&[0, 1], scale_about(P::new(0.0, 0.0), -1.0, 1.0)).unwrap();
        assert_eq!(d.shapes[0].params.satin_position, Some(20.0));
        assert_eq!(d.shapes[1].params.satin_position, Some(80.0));
        d.sync().unwrap();
        let again = Document::from_svg(&d.xml, "t", None).unwrap();
        assert_eq!(again.shapes[0].params.satin_position, Some(20.0));
        d.transform(&[0], scale_about(P::new(0.0, 0.0), 2.0, 2.0)).unwrap();
        assert_eq!(d.shapes[0].params.satin_position, Some(20.0));
    }

    #[test]
    fn duplicate_and_paste_keep_settings_and_place_copies() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        d.shapes[0].params.spacing = Some(0.3);
        d.shapes[0].color = [1, 2, 3];
        let b = bounds(&d, 0);
        let new = d.duplicate(&[0], P::new(50.0, 50.0)).unwrap();
        assert_eq!(new.len(), 1);
        let c = &d.shapes[new[0]];
        assert_eq!(svg::name_words(&c.id), vec!["box"]);
        assert_eq!(c.params.spacing, Some(0.3));
        assert_eq!(c.params.angle, Some(30.0));
        assert_eq!(c.color, [1, 2, 3]);
        let bc = bounds(&d, new[0]);
        assert!(
            (bc.min.x - b.min.x - 50.0).abs() < 0.05 && (bc.min.y - b.min.y - 50.0).abs() < 0.05
        );
        assert_eq!(svg::display_names(&d.shapes)[new[0]], "box (2)");

        // Paste into another document at the same place on the hoop.
        let frags = d.copy(&[0]).unwrap();
        let mut other = Document::empty();
        let got = other.paste(&frags, P::default()).unwrap();
        assert_eq!(got.len(), 1);
        let bo = svg::shapes_bounds(&other.shapes[got[0]..=got[0]]);
        assert!(
            (bo.center().x - b.center().x).abs() < 0.1 && (bo.width() - b.width()).abs() < 0.1,
            "{bo:?} vs {b:?}"
        );
    }

    #[test]
    fn transform_also_transforms_sibling_outline_edited_stitches() {
        let mut d = Document::from_svg(ART, "t", None).unwrap();
        let dot: Vec<usize> = (0..d.shapes.len())
            .filter(|&i| d.shapes[i].id == "dot")
            .collect();
        assert_eq!(dot.len(), 2, "fill + stroke");
        let run = vec![P::new(0.0, 0.0), P::new(10.0, 0.0), P::new(20.0, 5.0)];
        d.set_stitches(dot[1], crate::edited::Stitches::new(std::slice::from_ref(&run)));
        // Mirror only the fill index; the stroke shares the element and its edited stitches must follow.
        d.transform(&dot[..1], scale_about(P::new(0.0, 0.0), -1.0, 1.0))
            .unwrap();
        let st = d.shapes[dot[1]].stitches.as_ref().unwrap();
        let pts = st.placed(d.shapes[dot[1]].origin);
        assert!(pts[0][1].x < pts[0][0].x, "mirrored x order: {:?}", pts[0]);
    }
}
