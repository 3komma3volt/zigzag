//! A live trace is ordinary stitchable SVG under one movable frame.
//! Its source and mask use the same shared, non-rendering defs as photos.
use super::*;
use crate::geom::{affine_inv, affine_mul};
use references::{ReferenceSource, embedded_raster_data};
use std::sync::Arc;

pub(super) const SOURCE: &str = "data-zigzag-trace";
pub(super) const MASK: &str = "data-zigzag-trace-mask";
const SETTINGS: &str = "data-zigzag-trace-settings";

#[derive(Clone, Debug)]
pub struct SavedTrace {
    pub original: Arc<str>,
    pub mask: Option<Arc<str>>,
    pub settings: String,
}

pub(super) fn live_groups(xml: &str, sources: &[ReferenceSource]) -> Result<HashSet<String>> {
    let mut groups = HashSet::new();
    if sources.is_empty() || !xml.contains(SOURCE) {
        return Ok(groups);
    }
    let doc = svg::parse_xml(xml)?;
    let pictures = references::photo_pictures(&doc, sources);
    for node in doc.descendants().filter(|n| n.has_tag_name("g")) {
        if let (Some(id), Some(src)) = (node.attribute("id"), node.attribute(SOURCE))
            && node.has_attribute(SETTINGS)
            && pictures.get(src).is_some_and(|s| s.embedded_raster)
        {
            groups.insert(id.to_owned());
        }
    }
    Ok(groups)
}

impl Document {
    pub fn trace_id(&self, index: usize) -> Option<&str> {
        if self.traces.is_empty() {
            return None;
        }
        self.shapes
            .get(index)?
            .groups
            .iter()
            .find(|g| self.traces.contains(*g))
            .map(String::as_str)
    }

    pub(super) fn require_editable_paths(
        &self,
        indices: impl IntoIterator<Item = usize>,
    ) -> Result<()> {
        anyhow::ensure!(
            !indices.into_iter().any(|i| self.trace_id(i).is_some()),
            "Convert the trace to stitches before editing paths"
        );
        Ok(())
    }

    pub fn trace_members(&self, id: &str) -> Vec<usize> {
        (0..self.shapes.len())
            .filter(|&i| self.trace_id(i) == Some(id))
            .collect()
    }

    /// Include the entire trace even when a direct click hit just one path.
    pub fn expand_traces(&self, indices: &mut Vec<usize>) {
        if self.traces.is_empty() {
            return;
        }
        let groups: HashSet<_> = indices.iter().filter_map(|&i| self.trace_id(i)).collect();
        if groups.is_empty() {
            return;
        }
        let mut seen: HashSet<_> = indices.iter().copied().collect();
        indices.extend(
            (0..self.shapes.len()).filter(|&i| {
                self.trace_id(i).is_some_and(|g| groups.contains(g)) && seen.insert(i)
            }),
        );
    }

    pub(super) fn layout_ids(&self, indices: &[usize]) -> Vec<String> {
        if self.traces.is_empty() {
            return self.element_ids(indices);
        }
        let mut seen = HashSet::new();
        indices
            .iter()
            .filter_map(|&i| {
                let id = self.trace_id(i).unwrap_or(&self.shapes.get(i)?.id);
                (!id.is_empty() && seen.insert(id)).then(|| id.to_owned())
            })
            .collect()
    }

    pub fn saved_trace(&self, id: &str) -> Result<SavedTrace> {
        let doc = svg::parse_xml(&self.xml)?;
        let group = doc
            .descendants()
            .find(|n| n.has_tag_name("g") && n.attribute("id") == Some(id))
            .context("Trace not found")?;
        let pictures = references::photo_pictures(&doc, &self.references);
        let get = |attr: &str| -> Option<Arc<str>> {
            let source = pictures.get(group.attribute(attr)?)?;
            source.embedded_raster.then(|| source.source.clone())
        };
        Ok(SavedTrace {
            original: get(SOURCE).context("Missing trace picture")?,
            mask: get(MASK),
            settings: group
                .attribute(SETTINGS)
                .context("Missing trace settings")?
                .to_owned(),
        })
    }

    fn keep_picture(&mut self, data: Arc<str>) -> Result<String> {
        anyhow::ensure!(
            embedded_raster_data(&data).is_some(),
            "Expected an embedded raster"
        );
        let (id, tag) = self.photo_picture_for(ReferenceSource::new(data))?;
        if let Some(tag) = tag {
            insert_before_root_close(&mut self.xml, &tag)?;
        }
        Ok(id)
    }

    /// Whether object `i` is one of a live trace's paths: what it's sewn
    /// as is its trace's, until that's converted. (A photo's is its own.)
    pub fn traced_path(&self, i: usize) -> bool {
        self.trace_id(i).is_some() && self.shapes[i].photo.is_none()
    }

    /// Wrap a freshly added SVG or photo. The outer matrix maps a standard
    /// 100-unit square onto the visible bounds. A retrace keeps the frame's
    /// center, turn and scale: the frame grows or shrinks with what's in it
    /// (a crop, a background taken out), so the artwork isn't stretched.
    /// Threads changed since the last trace stay changed.
    pub fn keep_trace(
        &mut self,
        added: &[usize],
        saved: SavedTrace,
        replace: Option<&str>,
    ) -> Result<Vec<usize>> {
        let first = *added.first().context("Nothing to trace")?;
        let uid = self.shapes.get(first).context("Missing trace")?.uid;
        let mut bounds = crate::geom::Bounds::empty();
        for &i in added {
            let shape = self.shapes.get(i).context("Missing trace object")?;
            let b = svg::shapes_bounds(std::slice::from_ref(shape));
            if !b.is_empty() {
                bounds.add(b.min);
                bounds.add(b.max);
            }
        }
        anyhow::ensure!(!bounds.is_empty(), "Empty trace");
        let center = bounds.center();
        let w = bounds.width().max(1.) / 100.;
        let h = bounds.height().max(1.) / 100.;
        let frame = affine_mul(
            affine_inv(self.root_transform()?).context("Invalid canvas")?,
            [
                w / PX_TO_UNITS,
                0.,
                0.,
                h / PX_TO_UNITS,
                (center.x + self.offset.x) / PX_TO_UNITS,
                (center.y + self.offset.y) / PX_TO_UNITS,
            ],
        );
        let normalize = affine_inv(frame).context("Invalid trace frame")?;
        self.sync()?;
        let source = self.keep_picture(saved.original)?;
        let mask = match saved.mask {
            Some(data) => format!(r#" {MASK}="{}""#, self.keep_picture(data)?),
            None => String::new(),
        };
        let doc = svg::parse_xml(&self.xml)?;
        let by_id = elements_by_id(&doc);
        let child_id = &self
            .shapes
            .iter()
            .find(|s| s.uid == uid)
            .context("Missing trace contents")?
            .id;
        let child = by_id[child_id.as_str()]
            .ancestors()
            .find(|n| n.parent_element() == Some(doc.root_element()))
            .context("Missing trace wrapper")?;
        let old = replace
            .map(|id| {
                anyhow::ensure!(self.traces.contains(id), "Trace no longer exists");
                by_id.get(id).copied().context("Missing trace frame")
            })
            .transpose()?;
        let id = match replace {
            Some(id) => id.to_string(),
            None => loop {
                self.next_group += 1;
                let id = format!("Trace-{}", self.next_group);
                if !by_id.contains_key(id.as_str()) {
                    break id;
                }
            },
        };
        let pos = self.trace_members(&id).first().copied();
        let flags = pos.map(|i| (self.shapes[i].params.lock, self.shapes[i].params.hide));
        let recolored: HashMap<[u8; 3], [u8; 3]> = self
            .trace_members(&id)
            .iter()
            .map(|&i| &self.shapes[i])
            .filter(|s| s.photo.is_none() && s.color != s.paint)
            .map(|s| (s.paint, s.color))
            .collect();
        let matrix = old
            .map(|g| {
                let matrix = g
                    .attribute("transform")
                    .map(edit::parse_transform)
                    .unwrap_or(crate::geom::IDENTITY);
                // The old contents' own size is in what normalized them.
                let was = g
                    .children()
                    .find(|n| n.is_element())
                    .and_then(|n| n.attribute("transform"))
                    .map(edit::parse_transform);
                let grown = was.map_or((1., 1.), |m| (frame[0] * m[0], frame[3] * m[3]));
                affine_mul(matrix, [grown.0, 0., 0., grown.1, 0., 0.])
            })
            .unwrap_or(frame);
        let name = old
            .and_then(|g| g.attribute(GROUP_NAME_ATTR))
            .unwrap_or("Trace");
        self.next_group += 1;
        let body = format!(
            r#"<g id="{}" {GROUP_NAME_ATTR}="{}" transform="{}" {SOURCE}="{source}"{mask} {SETTINGS}="{}"><g id="tl-added-{}" transform="{}">{}</g></g>"#,
            xml_escape(&id),
            xml_escape(name),
            edit::fmt_matrix(matrix),
            xml_escape(&saved.settings),
            self.next_group,
            edit::fmt_matrix(normalize),
            &self.xml[child.range()]
        );
        let edits = if let Some(old) = old {
            vec![(old.range(), body), (child.range(), String::new())]
        } else {
            vec![(child.range(), body)]
        };
        self.xml = apply_edits(&self.xml, edits);
        self.read_again()?;
        let members = self.trace_members(&id);
        anyhow::ensure!(!members.is_empty(), "Trace frame could not be read");
        if let Some(pos) = pos {
            // Keep the original sewing slot even when explicit order tokens
            // put the new elements at the end of the SVG's sewing order.
            let moved: HashSet<_> = members.iter().map(|&i| self.shapes[i].uid).collect();
            let (mut new, mut rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shapes)
                .into_iter()
                .partition(|s| moved.contains(&s.uid));
            let parents = self.parent_transforms(
                &elements_by_id(&svg::parse_xml(&self.xml)?),
                std::slice::from_ref(&id),
            )?;
            let placement = affine_mul(parents[&id], matrix);
            for s in &mut new {
                if s.photo.is_none()
                    && let Some(&color) = recolored.get(&s.paint)
                {
                    s.color = color;
                }
                if let Some((lock, hide)) = flags {
                    s.params.lock = lock;
                    s.params.hide = hide;
                }
                if matches!(s.geometry, Geometry::Fill { .. })
                    && s.params.kind.unwrap_or(Kind::Fill) == Kind::Fill
                {
                    // Remove the square's aspect before turning the new fill.
                    let mut m = placement;
                    m[0] /= w;
                    m[1] /= w;
                    m[2] /= h;
                    m[3] /= h;
                    s.params.angle = Some(edit::turned_angle(s.params.fill_angle(), m));
                }
            }
            let pos = pos.min(rest.len());
            rest.splice(pos..pos, new);
            self.shapes = rest;
        }
        Ok(self.trace_members(&id))
    }

    pub(super) fn detach_trace(&mut self, id: &str) -> Result<()> {
        let xml = svg::parse_xml(&self.xml)?;
        let g = elements_by_id(&xml)
            .get(id)
            .copied()
            .context("Trace not found")?;
        let mut edits: Vec<_> = [SOURCE, MASK, SETTINGS]
            .into_iter()
            .filter_map(|key| Some((g.attribute_node(key)?.range(), String::new())))
            .collect();
        // Converting the last trace must not make the next open recenter
        // the entire design. Remember where its origin is.
        let root = xml.root_element();
        if !root.has_attribute(HOOP_ORIGIN) && hoop_canvas(root).is_some() {
            let at = root.range().start
                + 1
                + root.tag_name().name().len()
                + root_prefix_len(&self.xml, root.range().start);
            edits.push((at..at, format!(r#" {HOOP_ORIGIN}="{}""#, self.hoop_origin()?)));
        }
        self.xml = apply_edits(&self.xml, edits);
        self.traces.remove(id);
        self.rev = next_rev();
        Ok(())
    }

    /// Shapes become ordinary paths, each on its own: the trace's frame
    /// isn't left as a group a click would select all of. A photo becomes
    /// editable needle points.
    pub fn convert_trace(&mut self, id: &str) -> Result<Vec<usize>> {
        let members = self.trace_members(id);
        let first = *members.first().context("No trace selected")?;
        if self.shapes[first].photo.is_some() {
            return Ok(vec![self.photo_to_manual(first)?]);
        }
        let uids: Vec<usize> = members.iter().map(|&i| self.shapes[i].uid).collect();
        self.detach_trace(id)?;
        // Out into the group the trace is in, if any.
        let groups = &self.shapes[first].groups;
        let outer = groups.iter().position(|g| g == id).and_then(|at| Some(groups[..at].last()?.clone()));
        self.regroup(&members, outer.as_deref())?;
        Ok((0..self.shapes.len()).filter(|&i| uids.contains(&self.shapes[i].uid)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{P, rotate_about, scale_about, translation};

    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path id="a" fill="#ff0000" d="M0 0H20V20H0Z"/><path id="b" fill="#00aa00" d="M20 0H40V20H20Z"/></svg>"##;
    fn add(d: &mut Document, replace: Option<&str>) -> Vec<usize> {
        let added = d.add_svg(ART, Default::default()).unwrap();
        d.keep_trace(
            &added,
            SavedTrace {
                original: "data:image/png;base64,YQ==".into(),
                mask: Some("data:image/png;base64,Yg==".into()),
                settings: "v=1".into(),
            },
            replace,
        )
        .unwrap()
    }
    #[test]
    fn live_trace_moves_as_one_and_replaces_in_place() {
        let mut d = Document::empty();
        let indices = add(&mut d, None);
        assert_eq!(indices.len(), 2);
        let g = d.trace_id(indices[0]).unwrap().to_string();
        assert!(
            d.edit_path(0).is_err() && d.stitches_editable(1).is_err() && d.ungroup(&[0]).is_err()
        );
        d.transform(
            &[1],
            affine_mul(
                translation(P::new(50., 20.)),
                affine_mul(
                    rotate_about(P::default(), 34.),
                    scale_about(P::default(), 1.5, 0.75),
                ),
            ),
        )
        .unwrap();
        let before = svg::shapes_bounds(&d.shapes);
        add(&mut d, Some(&g));
        let after = svg::shapes_bounds(&d.shapes);
        assert!(
            (before.min - after.min).len() < 0.1 && (before.max - after.max).len() < 0.1,
            "{before:?} {after:?}"
        );
        let mut d = Document::from_svg(&d.to_svg().unwrap(), "again", None).unwrap();
        let reopened = svg::shapes_bounds(&d.shapes);
        assert!(
            (before.center() - reopened.center()).len() < 0.1,
            "{before:?} {reopened:?}"
        );
        assert_eq!(d.saved_trace(&g).unwrap().settings, "v=1");
        assert_eq!(d.trace_members(&g).len(), 2);
        let copy = d.duplicate(&[0], P::new(100., 0.)).unwrap();
        assert_eq!(copy.len(), 2);
        let other = d.trace_id(copy[0]).unwrap().to_string();
        assert_ne!(g, other);
        assert_eq!(d.to_svg().unwrap().matches("data:image/png").count(), 2);
        d.convert_trace(&g).unwrap();
        assert!(d.edit_path(0).is_ok());
        assert!(d.to_svg().unwrap().contains("data:image/png"));
        let mut kept = 0;
        d.recovery_with_sources(|_| kept += 1).unwrap();
        assert_eq!(kept, 2);
        d.delete(d.trace_members(&other)[0]).unwrap();
        let xml = d
            .recovery_with_sources(|_| panic!("unused picture"))
            .unwrap();
        assert!(!xml.contains("zigzag-session:"));
        assert_eq!(d.shapes.len(), 2);
        assert!(!d.to_svg().unwrap().contains("data:image/png"));
    }
    #[test]
    fn recovery_restores_trace_protection_and_editability() {
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        let xml = d.to_recovery_svg().unwrap();
        let mut r = Document::from_svg(&xml, "session", None).unwrap();
        assert!(r.trace_id(0).is_none());
        r.resolve_recovery_sources(|key| {
            Ok(d.references
                .iter()
                .find(|s| s.key() == key)
                .unwrap()
                .source
                .clone())
        })
        .unwrap();
        assert_eq!(r.trace_id(1), Some(id.as_str()));
        assert_eq!(
            r.saved_trace(&id).unwrap().mask,
            d.saved_trace(&id).unwrap().mask
        );
        assert!(r.edit_path(0).is_err());
        assert!(r.stitches_editable(1).is_err());
        add(&mut r, Some(&id));
        r.delete(1).unwrap();
        assert!(r.shapes.is_empty());
    }

    #[test]
    fn conversion_keeps_the_hoop_origin_and_guide_positions() {
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        let at = P::new(120., 45.);
        d.transform(&[0], translation(at)).unwrap();
        d.settings.guides.push(Guide {
            origin: at,
            angle: 90.,
        });
        for converted in [false, true] {
            if converted {
                d.convert_trace(&id).unwrap();
                let recovery = d
                    .recovery_with_sources(|_| panic!("converted source"))
                    .unwrap();
                assert!(!recovery.contains("zigzag-session:"));
            }
            let svg = d.to_svg().unwrap();
            assert_eq!(svg.contains(SOURCE), !converted);
            d = Document::from_svg(&svg, "saved", None).unwrap();
            assert!((svg::shapes_bounds(&d.shapes).center() - at).len() < 0.1);
            assert_eq!(d.settings.guides[0].origin, at);
        }
    }

    fn retrace(d: &mut Document, art: &str, id: Option<&str>) -> Vec<usize> {
        let added = d.add_svg(art, Default::default()).unwrap();
        let saved = SavedTrace {
            original: "data:image/png;base64,YQ==".into(),
            mask: None,
            settings: "v=1".into(),
        };
        d.keep_trace(&added, saved, id).unwrap()
    }

    #[test]
    fn a_retrace_of_another_shape_keeps_its_scale() {
        // The left half of ART: 20 x 20 mm of its 40 x 20.
        let half = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path id="a" fill="#ff0000" d="M0 0H20V20H0Z"/></svg>"##;
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        let size = |d: &Document| {
            let b = svg::shapes_bounds(&d.shapes);
            (b.width().round(), b.height().round(), b.center())
        };
        d.transform(&[0], scale_about(P::default(), 1.5, 1.5)).unwrap();
        d.transform(&[0], translation(P::new(70., -40.))).unwrap();
        let center = size(&d).2;
        for (art, w) in [(half, 300.), (ART, 600.)] {
            retrace(&mut d, art, Some(&id));
            let now = size(&d);
            assert_eq!((now.0, now.1), (w, 300.));
            assert!((now.2 - center).len() < 0.2, "{now:?}");
            d = Document::from_svg(&d.to_svg().unwrap(), "again", None).unwrap();
            assert!((size(&d).2 - center).len() < 0.2);
        }
        // Turned a quarter, it's the other side that halves.
        d.transform(&[0], rotate_about(center, 90.)).unwrap();
        retrace(&mut d, half, Some(&id));
        assert_eq!((size(&d).0, size(&d).1), (300., 300.));
    }

    #[test]
    fn threads_changed_on_a_trace_survive_a_retrace_and_a_save() {
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        d.shapes[0].color = [1, 2, 3];
        add(&mut d, Some(&id));
        let d = Document::from_svg(&d.to_svg().unwrap(), "again", None).unwrap();
        assert_eq!(d.shapes[0].color, [1, 2, 3]);
        assert_eq!(d.shapes[1].color, d.shapes[1].paint);
    }

    #[test]
    fn a_trace_added_to_a_reopened_design_leaves_it_where_it_was() {
        let mut d = Document::empty();
        d.add_svg(ART, Default::default()).unwrap();
        d.transform(&[0, 1], translation(P::new(300., 80.))).unwrap();
        // Reopened, it's in the middle.
        let mut d = Document::from_svg(&d.to_svg().unwrap(), "a", None).unwrap();
        let left = |d: &Document| svg::shapes_bounds(&d.shapes[..1]).min;
        let at = left(&d);
        d.settings.guides.push(Guide { origin: at, angle: 90. });
        add(&mut d, None);
        for step in 0..4 {
            d = Document::from_svg(&d.to_svg().unwrap(), "b", None).unwrap();
            assert!((left(&d) - at).len() < 0.2, "step {step}: {:?} {at:?}", left(&d));
            assert_eq!(d.settings.guides[0].origin, at);
            match step {
                // (Another hoop, then the trace converted.)
                0 => d.settings.hoop = (200., 300.),
                1 => drop(d.convert_trace("Trace-1").or_else(|_| {
                    let id = (0..d.shapes.len()).find_map(|i| d.trace_id(i).map(str::to_owned)).unwrap();
                    d.convert_trace(&id)
                }).unwrap()),
                _ => {}
            }
        }
    }

    #[test]
    fn a_trace_is_grouped_and_ungrouped_whole() {
        let mut d = Document::empty();
        d.add_svg(ART, Default::default()).unwrap();
        d.transform(&[0, 1], translation(P::new(0., 400.))).unwrap();
        let t = add(&mut d, None)[0];
        let trace = d.trace_id(t).unwrap().to_owned();
        let before: Vec<_> = d.shapes.iter().map(|s| svg::shapes_bounds(std::slice::from_ref(s)).center()).collect();
        // One of its paths named: the trace goes in whole.
        let g = d.group(&[0, t]).unwrap();
        let inside = |d: &Document, g: &str| d.shapes.iter().filter(|s| s.groups.iter().any(|x| x == g)).count();
        assert_eq!(inside(&d, &g), 3);
        assert_eq!(d.trace_members(&trace).len(), 2);
        let mut d = Document::from_svg(&d.to_svg().unwrap(), "g", None).unwrap();
        assert_eq!(d.trace_members(&trace).len(), 2);
        let t = d.trace_members(&trace)[0];
        // Nothing goes into a trace, and it stays where it is in its group.
        assert!(d.regroup(&[0], Some(&trace)).is_err());
        add(&mut d, Some(&trace));
        for (s, was) in d.shapes.iter().zip(&before) {
            assert!((svg::shapes_bounds(std::slice::from_ref(s)).center() - *was).len() < 0.2);
        }
        assert_eq!(d.ungroup(&[t]).unwrap(), 2);
        assert_eq!(inside(&d, &g), 1);
        assert_eq!(d.trace_members(&trace).len(), 2);
        assert!(d.ungroup(&[t]).is_err(), "its own paths stay together");
        // A trace alone in a group of its own.
        let own = d.group(&[t]).unwrap();
        assert_eq!(inside(&d, &own), 2);
        assert_eq!(d.trace_id(t), Some(trace.as_str()));
    }

    #[cfg(feature = "editor")]
    #[test]
    fn agents_recolor_and_convert_a_trace() {
        use crate::editor::{Editor, workspace::Workspace};
        let mut d = Document::empty();
        add(&mut d, None);
        let mut ed = Editor::new(d);
        ed.names = ed.doc.object_names();
        let mut ws = Workspace::default();
        let args = serde_json::json!({"object":ed.names[0],"color":"#6789ab"});
        assert!(ws.tool_set_object(&mut ed, &args).is_ok());
        assert_eq!(ed.doc.shapes[0].color, [0x67, 0x89, 0xab]);
        assert!(ed.doc.trace_id(0).is_some());
        let args = serde_json::json!({"object":ed.names[0]});
        assert!(ws.tool_convert_trace(&mut ed, &args).is_ok());
        assert!(ed.doc.trace_id(0).is_none());
        assert_eq!(ed.doc.shapes[0].color, [0x67, 0x89, 0xab]);
        assert!(ws.tool_convert_trace(&mut ed, &args).is_err(), "it isn't one now");
        let args = serde_json::json!({"object":ed.names[0],"kind":"satin"});
        assert!(ws.tool_set_object(&mut ed, &args).is_ok());
    }

    #[test]
    fn converted_parts_stand_alone_where_they_were() {
        let mut d = Document::empty();
        let before = d.add_svg(ART, Default::default()).unwrap();
        add(&mut d, None);
        let all: Vec<usize> = d.trace_members(d.trace_id(before.len()).unwrap());
        d.transform(&all, affine_mul(translation(P::new(70., -30.)), rotate_about(P::default(), 20.))).unwrap();
        let look = |d: &Document| -> Vec<_> {
            d.shapes.iter().map(|s| (s.uid, s.color, svg::shapes_bounds(std::slice::from_ref(s)))).collect()
        };
        let was = look(&d);
        let id = d.trace_id(all[0]).unwrap().to_owned();
        assert_eq!(d.convert_trace(&id).unwrap(), all);
        let check = |now: Vec<(usize, [u8; 3], crate::geom::Bounds)>, uids: bool| {
            assert_eq!(now.len(), was.len());
            for (a, b) in was.iter().zip(&now) {
                assert!(a.1 == b.1 && (!uids || a.0 == b.0), "sewn in the same order");
                assert!((a.2.min - b.2.min).len() < 0.1 && (a.2.max - b.2.max).len() < 0.1);
            }
        };
        check(look(&d), true);
        assert!(all.iter().all(|&i| !d.shapes[i].groups.contains(&id)), "no group of them all");
        check(look(&Document::from_svg(&d.to_svg().unwrap(), "again", None).unwrap()), false);
    }

    #[cfg(feature = "editor")]
    #[test]
    fn a_live_trace_has_no_direction_line_to_drag() {
        use crate::editor::{Editor, tool::Tool, workspace::Workspace};
        use epaint::emath::Rect;
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        let mut ed = Editor::new(d);
        let mut ws = Workspace::default();
        let rect = Rect::from_min_max([0., 0.].into(), [800., 600.].into());
        for live in [true, false] {
            if !live {
                ed.doc.convert_trace(&id).unwrap();
            }
            ed.set_selection(&[0]);
            ws.tool = Tool::Select;
            assert_eq!(ws.angle_indicator(&ed, rect, 0).is_none(), live);
            for tool in [Tool::Direct, Tool::Angle] {
                ws.tool = tool;
                assert_eq!(ws.has_editable_path(&mut ed), !live);
                assert_eq!(ws.editable_path(&mut ed).is_none(), live);
            }
        }
    }

    #[cfg(feature = "editor")]
    #[test]
    fn fix_issues_passes_a_trace_by() {
        use crate::editor::{Editor, workspace::Workspace};
        use crate::params::Kind;
        let narrow = r##"<svg xmlns="http://www.w3.org/2000/svg" width="2mm" height="30mm" viewBox="0 0 2 30"><path id="n" fill="#336699" d="M0 0H1.2V30H0Z"/></svg>"##;
        let mut d = Document::empty();
        d.add_svg(narrow, Default::default()).unwrap();
        d.transform(&[0], translation(P::new(100., 0.))).unwrap();
        let added = d.add_svg(narrow, Default::default()).unwrap();
        for s in &mut d.shapes {
            s.params.kind = Some(Kind::Fill);
        }
        let saved = SavedTrace {
            original: "data:image/png;base64,YQ==".into(),
            mask: None,
            settings: "v=1".into(),
        };
        d.keep_trace(&added, saved, None).unwrap();
        let mut ed = Editor::new(d);
        ed.names = ed.doc.object_names();
        let mut ws = Workspace::default();
        ws.plan_now(&mut ed);
        assert_eq!(ed.issues.len(), 2, "{:?}", ed.issues);
        let live = ed.issues.iter().find(|i| ed.doc.trace_id(i.shape.unwrap()).is_some()).unwrap().clone();
        assert!(ws.fix_options(&ed, &live).is_empty());
        assert_eq!(ws.fix_issues(&mut ed).made.len(), 1);
        for (i, s) in ed.doc.shapes.iter().enumerate() {
            let want = if ed.doc.trace_id(i).is_some() { Kind::Fill } else { Kind::Satin };
            assert_eq!(s.params.kind, Some(want));
        }
    }

    #[cfg(feature = "editor")]
    #[test]
    fn agent_edits_cannot_change_or_silently_delete_sibling_paths() {
        use crate::editor::{Editor, workspace::Workspace};
        let mut d = Document::empty();
        add(&mut d, None);
        let mut ed = Editor::new(d);
        ed.names = ed.doc.object_names();
        let mut ws = Workspace::default();
        let before = ed.doc.to_svg().unwrap();
        let args = serde_json::json!({"object":ed.names[0],"kind":"satin"});
        assert!(ws.tool_set_object(&mut ed, &args).is_err());
        // A path's thread and its stitches at once: neither.
        let both = serde_json::json!({"object":ed.names[0],"color":"#6789ab","angle_deg":20});
        assert!(ws.tool_set_object(&mut ed, &both).is_err());
        assert!(ws.tool_delete_object(&mut ed, &args).is_err());
        assert_eq!(ed.doc.to_svg().unwrap(), before);
        assert!(ed.undo.is_empty());
        let names = ed.names.clone();
        let args = serde_json::json!({"objects":names});
        assert!(ws.tool_delete_object(&mut ed, &args).is_ok());
        assert!(ed.doc.shapes.is_empty());
        assert_eq!(ed.deleted_names, names);
    }

    #[cfg(feature = "editor")]
    #[test]
    fn layer_flags_survive_while_per_path_edits_are_ignored() {
        use crate::editor::{Editor, History};
        let mut d = Document::empty();
        add(&mut d, None);
        let id = d.trace_id(0).unwrap().to_owned();
        let mut ed = Editor::new(d);
        let mut snap = None;
        ed.note_in_place_snap(&mut snap);
        let angle = ed.doc.shapes[0].params.angle;
        ed.doc.shapes[0].params.angle = Some(33.);
        assert!(!ed.finish_in_place(&mut snap, false, true, false).0);
        assert_eq!(ed.doc.shapes[0].params.angle, angle);
        for s in &mut ed.doc.shapes {
            s.params.lock = Some(true);
            s.params.hide = Some(true);
        }
        assert!(ed.finish_in_place(&mut snap, false, true, false).0);
        assert!(
            ed.doc
                .shapes
                .iter()
                .all(|s| s.params.locked() && s.params.hidden())
        );
        assert!(ed.step(History::Undo));
        assert!(
            ed.doc
                .shapes
                .iter()
                .all(|s| !s.params.locked() && !s.params.hidden())
        );
        assert!(ed.step(History::Redo));
        add(&mut ed.doc, Some(&id));
        assert!(
            ed.doc
                .shapes
                .iter()
                .all(|s| s.params.locked() && s.params.hidden())
        );
    }
}
