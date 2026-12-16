//! Opaque SVG image sources. Core never decodes a reference image; the
//! Studio renderer decodes `source` lazily. Placement and inherited
//! presentation remain on ordinary SVG elements in `Document::xml`.
//!
//! A photo (see [`crate::params::Kind::Photo`]) keeps its picture the
//! same way: an `<image>` in the file, its source held here. It isn't a
//! reference, though: it sits in `<defs>`, where nothing draws it, and
//! the photo's frame (an ordinary filled path) names it by id in
//! [`PHOTO`]. That one the planner does decode, to sew it (see
//! [`crate::photo`]).
use anyhow::{Context, Result, bail};
use std::sync::Arc;

const SLOT: &str = "data-zigzag-source-slot";
/// How strongly ZigZag draws an image, once that's been set (0 to 1): its
/// own setting, not the SVG's `opacity`, which other editors draw it by.
const SHOWN: &str = "data-reference-opacity";
/// How strongly one is drawn till then, of its own opacity: a backdrop,
/// for the stitches to stand out from.
pub const DIMMED: f32 = 0.35;
/// On a photo's frame: the id of the `<image>` that's its picture.
pub const PHOTO: &str = "data-zigzag-photo";
/// What the id of a photo's picture starts with. One that no frame names
/// any more isn't written to a file (see [`restore`]).
const PHOTO_ID: &str = "tl-photo-";
const RECOVERY_OFFSET: &str = "data-zigzag-session-offset";
const RECOVERY_SOURCE: &str = "zigzag-session:";

#[derive(Clone, Debug)]
pub struct ReferenceSource {
    key: String,
    /// Original href, shared across undo snapshots; never fetched, and
    /// not decoded here (a photo's is, once, to plan it: [`crate::photo::picture`]).
    pub source: Arc<str>,
    /// Whether the URI declares a supported embedded raster format. This is
    /// not image validation; decoding belongs to Studio (and, for a photo,
    /// to the planner).
    pub embedded_raster: bool,
}

impl ReferenceSource {
    pub(super) fn new(source: Arc<str>) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        static RUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let run = RUN.get_or_init(|| {
            // (No clock or process in a browser's WebAssembly: there the
            // keys are unique within the page, which is all it keeps.)
            #[cfg(target_arch = "wasm32")]
            let (now, pid) = (0u128, 0u32);
            #[cfg(not(target_arch = "wasm32"))]
            let (now, pid) = (
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                std::process::id(),
            );
            format!("{now:x}{pid:08x}")
        });
        let embedded_raster = embedded_raster_data(&source).is_some();
        Self {
            key: format!("{run}{:016x}", NEXT.fetch_add(1, Ordering::Relaxed)),
            source,
            embedded_raster,
        }
    }

    /// Stable across snapshots, edits and local recovery. Contains only hex digits.
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// The base64 data of a `data:` address that says it's a raster image of a
/// kind Studio decodes (it may be broken into lines, as Inkscape writes
/// it). Nothing is decoded or checked here.
pub fn embedded_raster_data(source: &str) -> Option<&str> {
    let (header, data) = source.split_once(',')?;
    // (`data:image/jpeg;base64`, in any case: nothing longer is one.)
    if header.len() > 40 {
        return None;
    }
    let header = header.trim().to_ascii_lowercase();
    let kind = header.strip_prefix("data:image/")?.strip_suffix(";base64")?;
    matches!(kind, "png" | "jpeg" | "jpg" | "gif" | "webp").then_some(data)
}

/// Private recovery addresses never name a filesystem path.
pub fn recovery_source_key(href: &str) -> Option<&str> {
    href.strip_prefix(RECOVERY_SOURCE)
        .filter(|s| (32..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn image(n: roxmltree::Node<'_, '_>) -> bool {
    n.is_element() && matches!(n.tag_name().name(), "image" | "feImage")
}

/// Remove all image elements, including unsupported/external images. Invalid
/// XML is an error: callers must not fall back to uploading the original.
pub fn reference_free_svg(xml: &str) -> Result<String> {
    let doc = crate::svg::parse_xml(xml).context("sanitizing SVG images")?;
    let ranges = doc
        .descendants()
        .filter(|n| image(*n))
        .filter(|n| !n.ancestors().skip(1).any(image))
        .map(|n| (n.range(), String::new()))
        .collect();
    Ok(super::apply_edits(xml, ranges))
}

pub(super) fn extract(xml: &str) -> Result<(String, Arc<[ReferenceSource]>)> {
    if !xml.contains("image") && !xml.contains("feImage") {
        return Ok((xml.to_owned(), Arc::from([])));
    }
    let doc = crate::svg::parse_xml(xml).context("reading SVG image sources")?;
    let mut sources = Vec::new();
    let mut edits = Vec::new();
    for n in doc.descendants().filter(|n| image(*n)) {
        // Private slots from an untrusted input cannot address our storage.
        if let Some(a) = n.attribute_node(SLOT) {
            edits.push((a.range(), String::new()));
        }
        let hrefs: Vec<_> = n.attributes().filter(|a| a.name() == "href").collect();
        let source = n
            .attribute("href")
            .or_else(|| n.attribute(("http://www.w3.org/1999/xlink", "href")));
        if let Some(source) = source {
            let slot = sources.len();
            sources.push(ReferenceSource::new(Arc::from(source)));
            for (i, a) in hrefs.iter().enumerate() {
                edits.push((
                    a.range(),
                    if i == 0 {
                        format!("{SLOT}=\"{slot}\"")
                    } else {
                        String::new()
                    },
                ));
            }
        }
    }
    Ok((super::apply_edits(xml, edits), sources.into()))
}

pub(super) fn source_for_id<'a>(
    xml: &str,
    sources: &'a [ReferenceSource],
    id: &str,
) -> Result<Option<&'a ReferenceSource>> {
    let doc = crate::svg::parse_xml(xml).context("reading SVG image")?;
    Ok(doc
        .descendants()
        .find(|n| image(*n) && n.attribute("id") == Some(id))
        .and_then(|n| n.attribute(SLOT))
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|i| sources.get(i)))
}

/// Whether `n` is a photo's picture: an image nothing draws, kept for the
/// frames that name it.
fn photo_picture(n: roxmltree::Node<'_, '_>) -> bool {
    n.has_tag_name("image") && n.attribute("id").is_some_and(|id| id.starts_with(PHOTO_ID))
}

/// The pictures a document keeps for its photos, by their ids.
pub(super) fn photo_pictures(
    doc: &roxmltree::Document<'_>,
    sources: &[ReferenceSource],
) -> std::collections::HashMap<String, ReferenceSource> {
    doc.descendants()
        .filter(|n| photo_picture(*n))
        .filter_map(|n| {
            let slot = n.attribute(SLOT)?.parse::<usize>().ok()?;
            Some((n.attribute("id")?.to_string(), sources.get(slot)?.clone()))
        })
        .collect()
}

const PICTURE_LINKS: [&str; 3] = [PHOTO, super::traces::SOURCE, super::traces::MASK];

/// Picture ids used by photos and traces in an element or group.
pub(super) fn pictures_in(xml: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for attr in PICTURE_LINKS {
        let mark = format!("{attr}=");
        let mut rest = xml;
        while let Some(at) = rest.find(&mark) {
            rest = &rest[at + mark.len()..];
            let Some(quote) = rest.bytes().next().filter(|&b| b == b'"' || b == b'\'') else {
                continue;
            };
            rest = &rest[1..];
            let Some(end) = rest.find(quote as char) else {
                break;
            };
            let id = &rest[..end];
            if !out.iter().any(|o| o == id) {
                out.push(id.to_string());
            }
            rest = &rest[end + 1..];
        }
    }
    out
}

/// `xml` with its photos' frames naming the pictures `renamed` says
/// (old id → new id) in place of the ones they named.
pub(super) fn rename_pictures(
    xml: &str,
    renamed: &std::collections::HashMap<String, String>,
) -> String {
    // One pass per attribute, as a new picture id may be another’s old id.
    let mut xml = xml.to_string();
    for attr in PICTURE_LINKS {
        let mark = format!("{attr}=");
        let mut out = String::with_capacity(xml.len());
        let mut rest = xml.as_str();
        while let Some(at) = rest.find(&mark) {
            out.push_str(&rest[..at + mark.len()]);
            rest = &rest[at + mark.len()..];
            let Some(quote) = rest.bytes().next().filter(|&b| b == b'"' || b == b'\'') else {
                continue;
            };
            out.push(quote as char);
            rest = &rest[1..];
            let end = rest.find(quote as char).unwrap_or(rest.len());
            let id = &rest[..end];
            out.push_str(renamed.get(id).map_or(id, String::as_str));
            rest = &rest[end..];
        }
        out.push_str(rest);
        xml = out;
    }
    xml
}

/// Pictures used by any photo or trace in the document.
fn pictures_named<'a>(doc: &'a roxmltree::Document<'_>) -> std::collections::HashSet<&'a str> {
    doc.descendants()
        .flat_map(|n| {
            PICTURE_LINKS
                .into_iter()
                .filter_map(move |a| n.attribute(a))
        })
        .collect()
}

/// Each photo's picture, by its frame's id: every frame that names one.
/// A frame whose picture isn't in the document (shared without its
/// images, say) is still a photo's, with none.
pub(super) fn photo_links(
    xml: &str,
    sources: &[ReferenceSource],
) -> Result<std::collections::HashMap<String, Option<ReferenceSource>>> {
    let doc = crate::svg::parse_xml(xml).context("reading the photos' pictures")?;
    let pictures: std::collections::HashMap<&str, &ReferenceSource> = doc
        .descendants()
        .filter(|n| n.has_tag_name("image"))
        .filter_map(|n| {
            let slot = n.attribute(SLOT)?.parse::<usize>().ok()?;
            Some((n.attribute("id")?, sources.get(slot)?))
        })
        .collect();
    Ok(doc
        .descendants()
        .filter_map(|n| {
            let picture = pictures.get(n.attribute(PHOTO)?).map(|p| (*p).clone());
            Some((n.attribute("id")?.to_string(), picture))
        })
        .collect())
}

// Undo snapshots still have the original sources. Neither a saved SVG nor
// a recovery needs an unused photo, trace source or mask on disk.
fn unused_picture(
    n: roxmltree::Node<'_, '_>,
    named: &std::collections::HashSet<&str>,
) -> Option<std::ops::Range<usize>> {
    if !photo_picture(n) || n.attribute("id").is_some_and(|id| named.contains(id)) {
        return None;
    }
    let alone = n.parent_element().filter(|p| {
        p.has_tag_name("defs") && p.children().filter(|c| c.is_element()).count() == 1
    });
    Some(alone.unwrap_or(n).range())
}

pub(super) fn restore(xml: &str, sources: &[ReferenceSource]) -> Result<String> {
    let doc = crate::svg::parse_xml(xml).context("saving SVG image sources")?;
    let named = pictures_named(&doc);
    let mut edits = Vec::new();
    for n in doc.descendants().filter(|n| image(*n)) {
        if let Some(range) = unused_picture(n, &named) {
            edits.push((range, String::new()));
            continue;
        }
        let Some(slot) = n.attribute_node(SLOT) else {
            continue;
        };
        let source = slot
            .value()
            .parse::<usize>()
            .ok()
            .and_then(|i| sources.get(i));
        let Some(source) = source else {
            bail!("missing SVG image source")
        };
        edits.push((
            slot.range(),
            format!("href=\"{}\"", super::xml_escape(&source.source)),
        ));
    }
    Ok(super::apply_edits(xml, edits))
}

/// An image viewport in design coordinates. Sources stay shared and opaque.
#[derive(Clone, Debug)]
pub struct ImagePlacement {
    pub id: String,
    pub label: Option<String>,
    pub parent_start: usize,
    pub source: ReferenceSource,
    pub corners: [crate::geom::P; 4],
    pub viewport: [f64; 2],
    pub hidden: bool,
    pub locked: bool,
    pub opacity: f32,
    /// How strongly it's drawn, if that's been set (see
    /// [`ImagePlacement::strength`]).
    pub shown: Option<f32>,
    pub aspect: String,
}

impl ImagePlacement {
    /// How strongly it's drawn, 0 to 1.
    pub fn strength(&self) -> f32 {
        self.shown.unwrap_or(self.opacity * DIMMED)
    }

    pub fn bounds(&self) -> crate::geom::Bounds {
        let mut b = crate::geom::Bounds::empty();
        for p in self.corners {
            b.add(p);
        }
        b
    }
}

fn length(value: &str, viewport: f64) -> Option<f64> {
    use svgtypes::LengthUnit as U;
    let l = value.parse::<svgtypes::Length>().ok()?;
    Some(
        l.number
            * match l.unit {
                U::None | U::Px => 1.,
                U::In => 96.,
                U::Cm => 96. / 2.54,
                U::Mm => 96. / 25.4,
                U::Pt => 96. / 72.,
                U::Pc => 16.,
                U::Percent => viewport / 100.,
                U::Em | U::Ex => return None,
            },
    )
}

impl super::Document {
    /// Small local recovery SVG. Opaque sources are persisted separately by Studio.
    pub fn to_recovery_svg(&self) -> Result<String> {
        self.recovery_with_sources(|_| {})
    }

    /// Report only the sources actually named in this recovery, in the
    /// same pass that replaces their slots with private session keys.
    pub fn recovery_with_sources(&self, mut keep: impl FnMut(&ReferenceSource)) -> Result<String> {
        let xml = self.render_xml()?.0;
        let doc = crate::svg::parse_xml(&xml)?;
        let root = doc.root_element();
        let mut edits = Vec::new();
        // Render may resize a native hoop before sync has adjusted its origin.
        // Always store the offset (even without reference images): a design
        // read back is centered on its artwork, and recovery, rehearsals and
        // step skips keep one off center where it was.
        let before = self.root_transform()?;
        // (The same root tag places it the same: not measured again, as
        // this runs at every autosave.)
        let start = root.range().start;
        let tag = xml[start..].find('>').map(|end| &xml[start..=start + end]);
        let after = if tag.is_some_and(|t| self.xml.contains(t)) {
            before
        } else {
            Self::measure_root_transform(&xml)?
        };
        let offset = self.offset
            + crate::geom::P::new(
                ((after[4] - before[4]) * crate::svg::PX_TO_UNITS).round(),
                ((after[5] - before[5]) * crate::svg::PX_TO_UNITS).round(),
            );
        let attr = format!("{RECOVERY_OFFSET}=\"{} {}\"", offset.x, offset.y);
        if let Some(a) = root.attribute_node(RECOVERY_OFFSET) {
            edits.push((a.range(), attr));
        } else {
            let at = root.range().start
                + xml[root.range()]
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .context("SVG opening tag")?;
            edits.push((at..at, format!(" {attr}")));
        }
        if !self.references.is_empty() {
            let named = pictures_named(&doc);
            for n in doc.descendants().filter(|n| image(*n)) {
                if let Some(range) = unused_picture(n, &named) {
                    edits.push((range, String::new()));
                    continue;
                }
                if let Some(slot) = n.attribute_node(SLOT) {
                    let source = self
                        .references
                        .get(slot.value().parse::<usize>()?)
                        .context("missing SVG image source")?;
                    keep(source);
                    edits.push((
                        slot.range(),
                        format!("href=\"{RECOVERY_SOURCE}{}\"", source.key()),
                    ));
                }
            }
        }
        Ok(super::apply_edits(&xml, edits))
    }

    /// Resolve only validated private source keys; never fetch an image URL or path.
    pub fn resolve_recovery_sources(
        &mut self,
        mut read: impl FnMut(&str) -> Result<Arc<str>>,
    ) -> Result<()> {
        let xml = crate::svg::parse_xml(&self.xml)?;
        if let Some(a) = xml.root_element().attribute_node(RECOVERY_OFFSET) {
            let values = a
                .value()
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<std::result::Result<Vec<_>, _>>()?;
            anyhow::ensure!(
                values.len() == 2 && values.iter().all(|v| v.is_finite()),
                "invalid recovery offset"
            );
            let offset = crate::geom::P::new(values[0], values[1]);
            super::translate(&mut self.shapes, self.offset - offset);
            self.offset = offset;
            self.xml = super::apply_edits(&self.xml, vec![(a.range(), String::new())]);
        }
        for source in Arc::make_mut(&mut self.references) {
            if source.source.starts_with(RECOVERY_SOURCE) {
                let key = recovery_source_key(&source.source)
                    .context("invalid recovery source key")?
                    .to_owned();
                *source = ReferenceSource::new(read(&key)?);
                source.key = key;
            }
        }
        // Session keys were opaque during import. Only resolved embedded
        // pictures can make their groups editable as traces.
        self.traces = super::traces::live_groups(&self.xml, &self.references)?;
        // Each photo holds its picture too: the one read, not the key it
        // was written as.
        if self.xml.contains(PHOTO) {
            let mut frames = photo_links(&self.xml, &self.references)?;
            for s in &mut self.shapes {
                if s.part == crate::svg::Part::Fill
                    && let Some(picture) = frames.remove(&s.id)
                {
                    s.photo = picture;
                }
            }
        }
        Ok(())
    }

    /// Image geometry uses the SVG coordinate system, never stitch shapes.
    pub fn images(&self) -> Result<Vec<ImagePlacement>> {
        use crate::geom::{affine_apply, affine_mul, translation};
        if self.references.is_empty() {
            return Ok(Vec::new());
        }
        let doc = crate::svg::parse_xml(&self.xml)?;
        let root = affine_mul(
            translation(-self.offset),
            affine_mul(
                [
                    crate::svg::PX_TO_UNITS,
                    0.,
                    0.,
                    crate::svg::PX_TO_UNITS,
                    0.,
                    0.,
                ],
                self.root_transform()?,
            ),
        );
        let root_node = doc.root_element();
        let view_box: Vec<f64> = root_node
            .attribute("viewBox")
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter_map(|v| v.parse().ok())
            .collect();
        let viewport = if view_box.len() == 4 {
            [view_box[2], view_box[3]]
        } else {
            [
                root_node
                    .attribute("width")
                    .and_then(|v| length(v, 300.))
                    .unwrap_or(300.),
                root_node
                    .attribute("height")
                    .and_then(|v| length(v, 150.))
                    .unwrap_or(150.),
            ]
        };
        let mut out = Vec::new();
        for n in doc.descendants().filter(|n| n.has_tag_name("image")) {
            if n.ancestors()
                .any(|a| a.is_element() && super::NON_RENDERED.contains(&a.tag_name().name()))
            {
                continue;
            }
            let Some(source) = n
                .attribute(SLOT)
                .and_then(|v| v.parse::<usize>().ok())
                .and_then(|i| self.references.get(i))
            else {
                continue;
            };
            let Some(id) = n.attribute("id") else {
                continue;
            };
            let number = |key, default| {
                n.attribute(key)
                    .and_then(|v| length(v, viewport[usize::from(matches!(key, "y" | "height"))]))
                    .unwrap_or(default)
            };
            let (x, y, w, h) = (
                number("x", 0.),
                number("y", 0.),
                number("width", 0.),
                number("height", 0.),
            );
            if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0. || h <= 0. {
                continue;
            }
            let mut m = root;
            let mut display_none = false;
            let mut hidden = false;
            let mut locked = false;
            let mut opacity = 1.;
            let chain: Vec<_> = n.ancestors().filter(|n| n.is_element()).collect();
            for (k, a) in chain.into_iter().rev().enumerate() {
                if k != 0 {
                    if let Some(t) = a.attribute("transform") {
                        m = affine_mul(m, super::edit::parse_transform(t));
                    }
                }
                let presentation = |key| {
                    a.attribute("style")
                        .and_then(|style| {
                            style
                                .split(';')
                                .filter_map(|s| s.split_once(':'))
                                .filter(|(k, _)| k.trim() == key)
                                .last()
                                .map(|(_, v)| v.trim())
                        })
                        .or_else(|| a.attribute(key))
                };
                display_none |= presentation("display") == Some("none");
                if let Some(v) = presentation("visibility") {
                    hidden = matches!(v, "hidden" | "collapse");
                }
                if let Some(v) = a.attribute("data-locked") {
                    locked = v == "true";
                }
                opacity *= presentation("opacity")
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .unwrap_or(1.)
                    .clamp(0., 1.);
            }
            out.push(ImagePlacement {
                id: id.into(),
                label: n
                    .attribute("data-name")
                    .or_else(|| {
                        n.attribute(("http://www.inkscape.org/namespaces/inkscape", "label"))
                    })
                    .or_else(|| (!id.starts_with("tl-")).then_some(id))
                    .map(str::to_owned),
                parent_start: n.parent_element().map_or(0, |p| p.range().start),
                source: source.clone(),
                corners: [
                    crate::geom::P::new(x, y),
                    crate::geom::P::new(x + w, y),
                    crate::geom::P::new(x + w, y + h),
                    crate::geom::P::new(x, y + h),
                ]
                .map(|p| affine_apply(m, p)),
                viewport: [w, h],
                hidden: hidden || display_none,
                locked,
                opacity,
                shown: n
                    .attribute(SHOWN)
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0., 1.)),
                aspect: n
                    .attribute("preserveAspectRatio")
                    .unwrap_or("xMidYMid meet")
                    .into(),
            });
        }
        Ok(out)
    }

    /// Carry local reference images into an incoming cloud document, in hoop
    /// coordinates. Write ordinary image elements, rather than copying local
    /// groups or styles which could change the incoming embroidery and grow
    /// with every synchronization.
    pub fn merge_references_from(&mut self, local: &super::Document) -> Result<()> {
        use crate::geom::{affine_inv, affine_mul, translation};
        if local.references.is_empty() {
            return Ok(());
        }

        let placements = local.images()?;
        // Non-rendered image sources (for example an SVG filter's feImage)
        // have no editable placement in Studio. Do not silently discard them.
        // Leave the original file untouched if their merge is unsupported.
        let local_doc = crate::svg::parse_xml(&local.xml)?;
        let source_nodes = local_doc
            .descendants()
            .filter(|n| image(*n) && n.attribute(SLOT).is_some() && !photo_picture(*n))
            .count();
        // (The photos' pictures aren't placed: they go with their frames,
        // below.)
        let pictures: Vec<(String, ReferenceSource)> = local_doc
            .descendants()
            .filter(|n| photo_picture(*n))
            .filter_map(|n| {
                let slot = n.attribute(SLOT)?.parse::<usize>().ok()?;
                Some((n.attribute("id")?.to_string(), local.references.get(slot)?.clone()))
            })
            .collect();
        drop(local_doc);
        anyhow::ensure!(
            placements.len() == source_nodes,
            "cannot merge SVG image sources without a reference placement"
        );

        // The root-transform probe and sync expect an explicit closing tag.
        // Expand an empty root before either of them reads it.
        let doc = crate::svg::parse_xml(&self.xml)?;
        let root = doc.root_element();
        let range = root.range();
        if self.xml[range.clone()].ends_with("/>") {
            let start = range.start + 1;
            let len = root.tag_name().name().len() + super::root_prefix_len(&self.xml, range.start);
            let closing = format!("></{}>", &self.xml[start..start + len]);
            self.xml.replace_range(range.end - 2..range.end, &closing);
        }
        self.sync()?;
        let doc = crate::svg::parse_xml(&self.xml)?;
        let root = doc.root_element();
        if self.shapes.is_empty()
            && self.references.is_empty()
            && super::hoop_canvas(root).is_some()
        {
            let ts = self.root_transform()?;
            let units = crate::svg::PX_TO_UNITS;
            self.offset = crate::geom::P::new((ts[4] * units).round(), (ts[5] * units).round());
        }
        let units = crate::svg::PX_TO_UNITS;
        let to_hoop = affine_mul(
            translation(-self.offset),
            affine_mul([units, 0., 0., units, 0., 0.], self.root_transform()?),
        );
        let from_hoop = affine_inv(to_hoop).context("incoming SVG root isn't invertible")?;
        let mut used: std::collections::HashSet<String> = doc
            .descendants()
            .filter_map(|n| n.attribute("id").map(str::to_owned))
            .collect();
        let mut sources = self.references.to_vec();
        let mut fragment = String::new();
        // A photo that came back without its picture gets the one it had.
        let named = pictures_named(&doc);
        let mut restored_photos = false;
        for (id, source) in pictures {
            if named.contains(id.as_str()) && used.insert(id.clone()) {
                fragment.push_str(&format!(
                    r#"<defs xmlns="http://www.w3.org/2000/svg"><image id="{}" {SLOT}="{}"/></defs>"#,
                    super::xml_escape(&id),
                    sources.len(),
                ));
                sources.push(source);
                restored_photos = true;
            }
        }
        for image in placements {
            let [w, h] = image.viewport;
            let [a, b, _, d] = image.corners;
            // The viewport's two axes and origin fully describe its affine
            // transform, including rotation, reflection and nonuniform scale.
            let x = (b - a) * (1. / w);
            let y = (d - a) * (1. / h);
            let matrix = affine_mul(from_hoop, [x.x, x.y, y.x, y.y, a.x, a.y]);
            anyhow::ensure!(
                matrix.iter().all(|v| v.is_finite()),
                "invalid reference placement"
            );
            let mut id = image.id;
            while !used.insert(id.clone()) {
                self.next_group += 1;
                id = format!("tl-{}", self.next_group);
            }
            let slot = sources.len();
            let label = image
                .label
                .as_deref()
                .map(|name| format!(" data-name=\"{}\"", super::xml_escape(name)))
                .unwrap_or_default();
            let shown = image
                .shown
                .map(|v| format!(" {SHOWN}=\"{v}\""))
                .unwrap_or_default();
            let visibility = if image.hidden { "hidden" } else { "visible" };
            fragment.push_str(&format!(
                r#"<image xmlns="http://www.w3.org/2000/svg" id="{}" {SLOT}="{slot}" x="0" y="0" width="{w}" height="{h}" transform="{}" opacity="{}" visibility="{visibility}" data-locked="{}" preserveAspectRatio="{}"{label}{shown}/>"#,
                super::xml_escape(&id),
                super::edit::fmt_matrix(matrix),
                image.opacity,
                image.locked,
                super::xml_escape(&image.aspect),
            ));
            sources.push(image.source);
        }
        let end = root.range().end;
        let at = root
            .children()
            .find(|n| {
                n.is_element()
                    && !matches!(n.tag_name().name(), "defs" | "title" | "desc" | "metadata")
            })
            .map(|n| n.range().start)
            .or_else(|| self.xml[..end].rfind("</"));
        self.xml
            .insert_str(at.context("incoming SVG closing tag")?, &fragment);
        self.references = sources.into();
        self.next_group = self.next_group.max(super::highest_numbered_id(&self.xml));
        self.rev = super::next_rev();
        if restored_photos {
            let mut frames = photo_links(&self.xml, &self.references)?;
            for s in &mut self.shapes {
                if s.part == crate::svg::Part::Fill
                    && let Some(picture) = frames.remove(&s.id)
                {
                    s.photo = picture;
                }
            }
            self.plan_rev = self.rev;
        }
        Ok(())
    }

    pub fn add_reference(&mut self, source: Arc<str>, width: f64, height: f64) -> Result<String> {
        if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
            bail!("invalid image viewport")
        }
        self.sync()?;
        let slot = self.references.len();
        let mut sources = self.references.to_vec();
        sources.push(ReferenceSource::new(source));
        self.next_group += 1;
        let id = format!("tl-{}", self.next_group);
        let root = self.root_transform()?;
        let inv =
            crate::geom::affine_inv(root).context("image placement needs an invertible root")?;
        let units = crate::svg::PX_TO_UNITS;
        let m = crate::geom::affine_mul(
            inv,
            [
                1. / units,
                0.,
                0.,
                1. / units,
                self.offset.x / units,
                self.offset.y / units,
            ],
        );
        let tag = format!(
            r#"<image id="{id}" {SLOT}="{slot}" x="{}" y="{}" width="{width}" height="{height}" transform="{}"/>"#,
            -width / 2.,
            -height / 2.,
            super::edit::fmt_matrix(m)
        );
        let xml = crate::svg::parse_xml(&self.xml)?;
        let root = xml.root_element();
        let end = root.range().end;
        // Imported references are backdrops in SVG editors as well as Studio.
        let at = root
            .children()
            .find(|n| {
                n.is_element()
                    && !matches!(
                        n.tag_name().name(),
                        "defs" | "title" | "desc" | "metadata" | "image"
                    )
            })
            .map(|n| n.range().start)
            .or_else(|| self.xml[..end].rfind("</"))
            .context("SVG closing tag")?;
        self.xml.insert_str(at, &tag);
        self.references = sources.into();
        self.rev = super::next_rev();
        Ok(id)
    }

    /// The id of `source` as a photo's picture in this document: the one
    /// it keeps already, if it has that picture (a photo placed twice, or
    /// pasted back where it came from, shares it), or a new one. A new one
    /// is kept from now on (`references`); its tag, to put in the
    /// document's XML with the frames that name it, comes back with it.
    pub(super) fn photo_picture_for(&mut self, source: ReferenceSource) -> Result<(String, Option<String>)> {
        let doc = crate::svg::parse_xml(&self.xml).context("reading the photos' pictures")?;
        let mut kept: Vec<(String, ReferenceSource)> = photo_pictures(&doc, &self.references).into_iter().collect();
        drop(doc);
        // (The lowest id first, so which is reused doesn't depend on the
        // map's order.)
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some((id, _)) = kept
            .iter()
            .find(|(_, s)| Arc::ptr_eq(&s.source, &source.source) || *s.source == *source.source)
        {
            return Ok((id.clone(), None));
        }
        let slot = self.references.len();
        let mut sources = self.references.to_vec();
        sources.push(source);
        self.references = sources.into();
        let id = loop {
            self.next_group += 1;
            let id = format!("{PHOTO_ID}{}", self.next_group);
            if !self.xml.contains(&format!("\"{id}\"")) {
                break id;
            }
        };
        Ok((id.clone(), Some(format!("<defs><image id=\"{id}\" {SLOT}=\"{slot}\"/></defs>\n"))))
    }

    /// Add a photo: a frame `size_mm` wide and tall, its middle at
    /// `center_mm` on the hoop, sewn from the picture `source` (an
    /// embedded image, as `data:image/…;base64`) as `params` say, in
    /// `thread`. The picture goes into the document, to be saved with it.
    /// Returns the new object's index.
    pub fn add_photo(
        &mut self,
        source: Arc<str>,
        size_mm: (f64, f64),
        center_mm: (f64, f64),
        params: &crate::params::Params,
        thread: [u8; 3],
    ) -> Result<usize> {
        let (w, h) = (size_mm.0 * 10.0, size_mm.1 * 10.0);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            bail!("a photo needs a size")
        }
        if embedded_raster_data(&source).is_none() {
            bail!("a photo's picture is kept in the design: a PNG, JPEG, GIF or WebP image")
        }
        self.sync()?;
        // (A picture it has already, placed again, is the same picture.)
        let (picture, defs) = self.photo_picture_for(ReferenceSource::new(source))?;
        self.next_group += 1;
        let frame = format!("tl-{}", self.next_group);
        // Hoop units → the SVG's user units.
        let root = self.root_transform()?;
        let inv = crate::geom::affine_inv(root).context("a photo needs an invertible root")?;
        let units = crate::svg::PX_TO_UNITS;
        let m = crate::geom::affine_mul(
            inv,
            [1. / units, 0., 0., 1. / units, self.offset.x / units, self.offset.y / units],
        );
        let (cx, cy) = (center_mm.0 * 10.0, center_mm.1 * 10.0);
        // (From the picture's top left, clockwise: the planner reads the
        // frame's corners back in this order.)
        let d: Vec<String> = [(-w, -h), (w, -h), (w, h), (-w, h)]
            .iter()
            .enumerate()
            .map(|(i, (dx, dy))| {
                let p = crate::geom::affine_apply(m, crate::geom::P::new(cx + dx / 2.0, cy + dy / 2.0));
                format!("{}{} {}", if i == 0 { "M" } else { "L" }, p.x, p.y)
            })
            .collect();
        let tags = format!(
            "{}<path id=\"{frame}\" {PHOTO}=\"{picture}\" d=\"{} Z\" fill=\"#{:02x}{:02x}{:02x}\"/>\n",
            defs.unwrap_or_default(),
            d.join(" "),
            thread[0],
            thread[1],
            thread[2],
        );
        super::insert_before_root_close(&mut self.xml, &tags)?;
        let uids = self.uid_map(&std::collections::HashMap::new());
        self.import(&uids)?;
        let i = self
            .shapes
            .iter()
            .position(|s| s.id == frame && s.photo.is_some())
            .context("the photo's frame wasn't read back")?;
        // (Its name takes its settings at the next write: found by its uid.)
        let uid = self.shapes[i].uid;
        let at = |d: &Self| d.shapes.iter().position(|s| s.uid == uid).context("the photo's frame wasn't read back");
        // (Its settings go into its name at the next write, as any
        // object's do.)
        let s = &mut self.shapes[i];
        s.params = crate::params::Params {
            kind: Some(crate::params::Kind::Photo),
            ..params.clone()
        };
        self.sync()?;
        at(self)
    }

    /// Make the photo at `index` plain needle points: a path of manual
    /// stitches in its place, a point wherever the needle goes in as the
    /// photo is sewn now (a line of them for each line of its sewing), to
    /// be edited one by one. Its picture and its settings are let go (the
    /// picture is no longer saved once no photo keeps it); its thread, its
    /// place in the order and what the thread does before and after it
    /// stay. Returns the object's index.
    pub fn photo_to_manual(&mut self, index: usize) -> Result<usize> {
        use crate::bezier::{Anchor, SubPath};
        use crate::params::{Kind, Params};
        let shape = self.shapes.get(index).with_context(|| format!("no object {index}"))?;
        let (Some(source), crate::svg::Geometry::Fill { rings, rule }) = (&shape.photo, &shape.geometry) else {
            bail!("only a photo has stitches of its own to keep")
        };
        let lines = match &shape.stitches {
            Some(edited) => edited.placed(shape.origin),
            None => {
                let picture = crate::photo::picture(source)?;
                crate::photo::sew_frame(&picture, rings, *rule, &crate::photo::FlashOptions::of(&shape.params))?
            }
        };
        let (uid, color, own) = (shape.uid, shape.color, shape.params.clone());
        if let Some(id) = self.trace_id(index).map(str::to_owned) {
            self.detach_trace(&id)?;
        }
        self.sync()?;
        let at = |d: &Self| d.shapes.iter().position(|s| s.uid == uid).context("the photo went away");
        let index = at(self)?;
        // The needle points in the frame's own coordinates, where the
        // frame was: under whatever its groups have been moved by.
        let tree = self.parsed()?;
        let (_, m) = self.usvg_path(&tree, index)?;
        let inv = crate::geom::affine_inv(m).context("the photo is squashed flat")?;
        let path: Vec<SubPath> = lines
            .iter()
            .map(|l| SubPath { anchors: l.iter().map(|&p| Anchor::corner(p)).collect(), closed: false })
            .collect();
        let d = crate::bezier::to_svg_d(&crate::bezier::transform(&path, inv));
        // (Drawn half a millimetre wide, as a line that's drawn is.)
        let width = 5.0 * (inv[0] * inv[3] - inv[1] * inv[2]).abs().sqrt();
        let was = self.shapes[index].id.clone();
        let has_sibling_stroke = self
            .shapes
            .iter()
            .any(|s| s.id == was && s.part == crate::svg::Part::Stroke);
        self.next_group += 1;
        // (What stays of how it's sewn goes in its name, as any object's
        // settings do: its place in the order is read from there.)
        let kept = Params {
            kind: Some(Kind::Manual),
            thread: own.thread,
            order: own.order,
            via: own.via,
            trim: own.trim,
            trim_before: own.trim_before,
            stop: own.stop,
            join: own.join,
            keep: own.keep,
            agent_set: own.agent_set,
            hide: own.hide,
            lock: own.lock,
            ..Params::default()
        };
        let id = format!("drawing_{}_{}", self.next_group, kept.tokens().join("_"));
        let edits = {
            let doc = crate::svg::parse_xml(&self.xml).context("parsing document")?;
            let by_id = super::elements_by_id(&doc);
            let n = *by_id.get(was.as_str()).with_context(|| format!("element {was} not found"))?;
            let turned = n
                .attribute("transform")
                .map(|t| format!(" transform=\"{}\"", super::xml_escape(t)))
                .unwrap_or_default();
            let tag = format!(
                "<path id=\"{id}\"{turned} d=\"{d}\" fill=\"none\" stroke=\"#{:02x}{:02x}{:02x}\" stroke-width=\"{width:.3}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                color[0], color[1], color[2],
            );
            if has_sibling_stroke {
                // Keep the element's outline (Part::Stroke) intact while stripping
                // its fill and photo link, and place the new manual stitch path
                // right before it in sewing order.
                let mut e = Vec::new();
                e.push((n.range().start..n.range().start, format!("{tag}\n")));
                if let Some(a) = n.attribute_node(PHOTO) {
                    e.push((a.range(), String::new()));
                }
                if let Some(a) = n.attribute_node(crate::edited::ATTR) {
                    e.push((a.range(), String::new()));
                }
                if let Some(a) = n.attribute_node("fill") {
                    e.push((a.range(), "fill=\"none\"".to_string()));
                } else {
                    let insert = n.range().start
                        + self.xml[n.range()]
                            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                            .unwrap_or(0);
                    e.push((insert..insert, " fill=\"none\"".to_string()));
                }
                // (A fill in its style would win over the attribute: the
                // last one there is said to be none.)
                if let Some(a) = n.attribute_node("style")
                    && a.value().contains("fill")
                {
                    let style = a.value().trim_end().trim_end_matches(';').replace('"', "&quot;");
                    e.push((a.range(), format!("style=\"{style};fill:none\"")));
                }
                e
            } else {
                vec![(n.range(), tag)]
            }
        };
        self.xml = super::apply_edits(&self.xml, edits);
        // (The same object as the frame was, though it's a line now.)
        let mut uids = self.uid_map(&std::collections::HashMap::new());
        uids.insert((id, crate::svg::Part::Stroke), uid);
        self.import(&uids)?;
        at(self)
    }

    pub fn transform_images(&mut self, ids: &[String], m: crate::geom::Affine) -> Result<()> {
        use crate::geom::{affine_inv, affine_mul, translation};
        if !m.iter().all(|v| v.is_finite()) || affine_inv(m).is_none() {
            bail!("that would flatten the object to nothing")
        }
        let root = affine_mul(
            translation(-self.offset),
            affine_mul(
                [
                    crate::svg::PX_TO_UNITS,
                    0.,
                    0.,
                    crate::svg::PX_TO_UNITS,
                    0.,
                    0.,
                ],
                self.root_transform()?,
            ),
        );
        self.edit_images(ids, |n| {
            let mut parent = root;
            let chain: Vec<_> = n.ancestors().skip(1).filter(|n| n.is_element()).collect();
            for a in chain.into_iter().rev().skip(1) {
                parent = affine_mul(
                    parent,
                    a.attribute("transform")
                        .map(super::edit::parse_transform)
                        .unwrap_or(crate::geom::IDENTITY),
                );
            }
            let old = n
                .attribute("transform")
                .map(super::edit::parse_transform)
                .unwrap_or(crate::geom::IDENTITY);
            let inv = affine_inv(parent).context("image parent isn't invertible")?;
            Ok(Some((
                "transform",
                super::edit::fmt_matrix(affine_mul(inv, affine_mul(m, affine_mul(parent, old)))),
            )))
        })
    }

    /// Draw images this strongly, 0 to 1.
    pub fn set_image_strength(&mut self, ids: &[String], to: f32) -> Result<()> {
        if !to.is_finite() {
            bail!("invalid image opacity")
        }
        let to = format!("{:.2}", to.clamp(0., 1.));
        self.edit_images(ids, |_| Ok(Some((SHOWN, to.clone()))))
    }

    pub fn image_flag(&mut self, ids: &[String], lock: bool, on: bool) -> Result<()> {
        self.edit_images(ids, |n| {
            if lock {
                return Ok(Some(("data-locked", on.to_string())));
            }
            let mut style = n
                .attribute("style")
                .unwrap_or("")
                .split(';')
                .filter(|s| {
                    let key = s.split(':').next().unwrap_or("").trim();
                    !s.trim().is_empty() && key != "visibility" && (on || key != "display")
                })
                .collect::<Vec<_>>()
                .join(";");
            style.push_str(if on {
                ";visibility:hidden"
            } else {
                ";display:inline;visibility:visible"
            });
            Ok(Some(("style", style)))
        })
    }

    /// Change stacking order among sibling images, without moving vector
    /// artwork, changing parent transforms, or copying raster bytes.
    pub fn reorder_image(&mut self, moving: &str, target: &str, above: bool) -> Result<bool> {
        if moving == target {
            return Ok(false);
        }
        self.sync()?;
        let doc = crate::svg::parse_xml(&self.xml)?;
        let find = |id: &str| {
            doc.descendants()
                .find(|n| n.has_tag_name("image") && n.attribute("id") == Some(id))
        };
        let Some(from) = find(moving) else {
            return Ok(false);
        };
        let Some(to) = find(target) else {
            return Ok(false);
        };
        let Some(parent) = from.parent_element() else {
            return Ok(false);
        };
        if to.parent_element() != Some(parent) {
            return Ok(false);
        }
        let nodes: Vec<_> = parent
            .children()
            .filter(|n| n.has_tag_name("image"))
            .collect();
        let mut order: Vec<_> = (0..nodes.len()).collect();
        let i = nodes.iter().position(|n| *n == from).unwrap();
        let j = nodes.iter().position(|n| *n == to).unwrap();
        order.remove(i);
        let at = order.iter().position(|&k| k == j).unwrap() + usize::from(above);
        order.insert(at, i);
        if order.iter().copied().eq(0..nodes.len()) {
            return Ok(false);
        }
        let edits = nodes
            .iter()
            .zip(order)
            .map(|(n, k)| (n.range(), self.xml[nodes[k].range()].to_owned()))
            .collect();
        self.xml = super::apply_edits(&self.xml, edits);
        self.rev = super::next_rev();
        Ok(true)
    }

    pub fn delete_images(&mut self, ids: &[String]) -> Result<()> {
        self.edit_images(ids, |_| Ok(None))?;
        // Only the undo snapshots that still contain a removed image should
        // retain its source. Remap the live slots without copying image bytes.
        let doc = crate::svg::parse_xml(&self.xml)?;
        let mut remap = std::collections::HashMap::new();
        let mut sources = Vec::new();
        let mut edits = Vec::new();
        for n in doc.descendants().filter(|n| image(*n)) {
            let Some(slot) = n.attribute_node(SLOT) else {
                continue;
            };
            let old = slot.value().parse::<usize>()?;
            let source = self
                .references
                .get(old)
                .context("missing SVG image source")?;
            let next = *remap.entry(old).or_insert_with(|| {
                let next = sources.len();
                sources.push(source.clone());
                next
            });
            if next != old {
                edits.push((slot.range_value(), next.to_string()));
            }
        }
        self.xml = super::apply_edits(&self.xml, edits);
        self.references = sources.into();
        Ok(())
    }

    fn edit_images(
        &mut self,
        ids: &[String],
        mut f: impl FnMut(roxmltree::Node<'_, '_>) -> Result<Option<(&'static str, String)>>,
    ) -> Result<()> {
        self.sync()?;
        let doc = crate::svg::parse_xml(&self.xml)?;
        let mut edits = Vec::new();
        for n in doc.descendants().filter(|n| {
            n.has_tag_name("image")
                && n.attribute("id")
                    .is_some_and(|id| ids.iter().any(|i| i == id))
        }) {
            match f(n)? {
                None => edits.push((n.range(), String::new())),
                Some((key, value)) => {
                    let attr = format!("{key}=\"{}\"", super::xml_escape(&value));
                    if let Some(a) = n.attribute_node(key) {
                        edits.push((a.range(), attr));
                    } else {
                        let at = n.range().start
                            + self.xml[n.range()].find(char::is_whitespace).unwrap_or(6);
                        edits.push((at..at, format!(" {attr}")));
                    }
                }
            }
        }
        self.xml = super::apply_edits(&self.xml, edits);
        self.rev = super::next_rev();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    // Intentionally invalid image bytes: the document must not try to decode.
    const URI: &str = "data:image/png;base64,NOT_IMAGE_BYTES";
    const OTHER: &str = "data:image/png;base64,OTHER_IMAGE_BYTES";

    /// A file with a `<!DOCTYPE>` (Illustrator's, older Inkscape's) and a
    /// picture in it opens, is edited, saved and shared: the picture's
    /// code reads it as the rest does (see `svg::parse_xml`).
    #[test]
    fn a_file_with_a_doctype_and_a_picture_opens_and_is_shared() {
        let svg = format!(
            r##"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg version="1.1" xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40">
  <image id="photo" x="2" y="2" width="20" height="10" href="{URI}"/>
  <rect id="a" x="5" y="5" width="10" height="10" fill="#c00"/>
</svg>"##
        );
        let mut d = Document::from_svg(&svg, "t", None).unwrap();
        assert_eq!((d.shapes.len(), d.references.len()), (1, 1));
        assert_eq!(d.images().unwrap().len(), 1);
        d.transform(&[0], [1.0, 0.0, 0.0, 1.0, 1.0, 0.0]).unwrap();
        let id = d.add_reference(Arc::from(URI), 100.0, 50.0).unwrap();
        d.image_flag(&[id], true, true).unwrap();
        let saved = d.to_svg().unwrap();
        assert!(saved.contains("<!DOCTYPE") && saved.matches(URI).count() == 2);
        let shared = d.to_svg_without_references().unwrap();
        assert!(shared.contains("<!DOCTYPE") && !shared.contains("<image"));
        // (And one with no picture, which is shared the same way.)
        let no_picture = svg.lines().filter(|l| !l.contains("<image")).collect::<Vec<_>>().join("\n");
        let d = Document::from_svg(&no_picture, "t", None).unwrap();
        assert!(d.to_svg_without_references().unwrap().contains("<rect"));
    }

    /// An embedded picture is known as one however its address is written:
    /// `jpg` for `jpeg`, in capitals, and broken into lines.
    #[test]
    fn an_embedded_picture_is_known_however_its_written() {
        for (source, data) in [
            ("data:image/png;base64,AAAA", Some("AAAA")),
            ("data:image/jpg;base64,AAAA", Some("AAAA")),
            ("DATA:IMAGE/JPEG;BASE64,AAAA", Some("AAAA")),
            ("data:image/png;base64,AA AA\nAA", Some("AA AA\nAA")),
            ("data:image/svg+xml;base64,AAAA", None),
            ("data:image/png,AAAA", None),
            ("https://example.com/a.png", None),
            ("photos/a,b.png", None),
        ] {
            assert_eq!(embedded_raster_data(source), data, "{source}");
            assert_eq!(ReferenceSource::new(Arc::from(source)).embedded_raster, data.is_some());
        }
    }
    fn svg(href: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="200" height="100" viewBox="-20 10 100 50"><g transform="translate(7 9) rotate(15)" opacity="0.6" visibility="hidden" inkscape:groupmode="layer" data-locked="true"><image id="photo" x="-4" y="12" width="30" height="18" transform="scale(2 3)" opacity="0.4" preserveAspectRatio="xMaxYMin slice" xlink:href="{href}"/></g><path id="art" d="M0 0H10V10H0Z" fill="red"/></svg>"#
        )
    }

    #[test]
    fn merging_references_preserves_transforms_presentation_and_unique_ids() {
        let local = Document::from_svg(&svg(URI), "local", None).unwrap();
        let before = local.images().unwrap()[0].clone();
        for incoming in [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="150" viewBox="-50 -30 150 75"><path id="photo" d="M50 20H80V40H50Z"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="-50 -50 100 100"/>"#,
        ] {
            let mut target = Document::from_svg(incoming, "remote", None).unwrap();
            let shapes = target.shapes.len();
            target.merge_references_from(&local).unwrap();
            let xml = target.to_svg().unwrap();
            let parsed = crate::svg::parse_xml(&xml).unwrap();
            let ids: Vec<_> = parsed
                .descendants()
                .filter_map(|n| n.attribute("id"))
                .collect();
            let unique: std::collections::HashSet<_> = ids.iter().collect();
            assert_eq!(ids.len(), unique.len());
            let reopened = Document::from_svg(&xml, "merged", None).unwrap();
            assert_eq!(reopened.shapes.len(), shapes);
            let image = &reopened.images().unwrap()[0];
            assert_eq!(&*image.source.source, URI);
            assert_eq!(image.hidden, before.hidden);
            assert_eq!(image.locked, before.locked);
            assert_eq!(image.opacity, before.opacity);
            assert_eq!(image.aspect, before.aspect);
            for (a, b) in image.corners.iter().zip(before.corners) {
                assert!((*a - b).len() < 0.01, "{a:?} != {b:?}");
            }
            assert!(!xml.contains("data-zigzag-reference"));
        }
    }

    #[test]
    fn how_strongly_an_image_is_drawn_is_kept_apart_from_its_own_opacity() {
        let mut d = super::super::Document::from_svg(&svg(URI), "t", None).unwrap();
        let before = d.images().unwrap()[0].clone();
        assert_eq!(before.shown, None);
        assert!((before.strength() - before.opacity * 0.35).abs() < 1e-6, "dimmed, as ever");
        let ids = [before.id.clone()];
        // All the way, whatever its own (and its group's) opacity.
        d.set_image_strength(&ids, 1.).unwrap();
        assert_eq!(d.images().unwrap()[0].strength(), 1.);
        d.set_image_strength(&ids, 0.6).unwrap();
        let set = d.images().unwrap()[0].clone();
        assert_eq!((set.strength(), set.opacity), (0.6, before.opacity));
        assert!(d.set_image_strength(&ids, f32::NAN).is_err());
        // Saved, kept for recovery, and carried into a cloud copy.
        let saved = super::super::Document::from_svg(&d.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(saved.images().unwrap()[0].strength(), 0.6);
        assert!(d.to_recovery_svg().unwrap().contains("data-reference-opacity=\"0.60\""));
        let mut cloud = super::super::Document::empty();
        cloud.merge_references_from(&d).unwrap();
        assert_eq!(cloud.images().unwrap()[0].strength(), 0.6);
        // One that was never set stays so.
        d.set_image_strength(&ids, 7.).unwrap();
        assert_eq!(d.images().unwrap()[0].strength(), 1.);
        let plain = super::super::Document::from_svg(&svg(URI), "t", None).unwrap();
        let mut cloud = super::super::Document::empty();
        cloud.merge_references_from(&plain).unwrap();
        assert_eq!(cloud.images().unwrap()[0].shown, None);
    }

    #[test]
    fn repeated_cloud_merges_do_not_copy_local_styles_or_grow_groups() {
        let local_svg = svg(URI).replace("</svg>", "<style>path { fill: red; }</style><defs><linearGradient id=\"local-gradient\"/></defs></svg>");
        let mut local = Document::from_svg(&local_svg, "local", None).unwrap();
        let before = local.images().unwrap()[0].clone();
        let mut remote = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="-20 10 100 50"><path id="art" d="M0 0H10V10H0Z" fill="blue"/></svg>"#.to_owned();
        let mut size = None;
        for _ in 0..5 {
            let mut incoming = Document::from_svg(&remote, "remote", None).unwrap();
            incoming.merge_references_from(&local).unwrap();
            let merged = incoming.to_svg().unwrap();
            assert!(!merged.contains("<style"));
            assert!(!merged.contains("local-gradient"));
            assert!(!merged.contains("<g "));
            if let Some(size) = size {
                assert_eq!(merged.len(), size);
            }
            size = Some(merged.len());
            local = Document::from_svg(&merged, "local", None).unwrap();
            assert_eq!(local.shapes.len(), 1);
            assert_eq!(local.shapes[0].color, [0, 0, 255]);
            let images = local.images().unwrap();
            assert_eq!(images.len(), 1);
            assert_eq!(&*images[0].source.source, URI);
            for (a, b) in images[0].corners.iter().zip(before.corners) {
                assert!((*a - b).len() < 0.01);
            }
            remote = local.to_svg_without_references().unwrap();
        }
    }

    #[test]
    fn recovery_keys_are_stable_and_sync_does_not_invalidate_geometry() {
        let mut d = Document::from_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M0 0H10V10H0Z"/></svg>"#, "art", None).unwrap();
        let rev = d.plan_rev();
        let id = d.add_reference(Arc::from(URI), 200., 100.).unwrap();
        d.image_flag(&[id.clone()], true, true).unwrap();
        d.transform_images(
            &[id],
            crate::geom::translation(crate::geom::P::new(40., 10.)),
        )
        .unwrap();
        d.sync().unwrap();
        assert_eq!(d.plan_rev(), rev);
        let source = d.references[0].source.clone();
        let key = d.references[0].key().to_owned();
        let xml = d.to_recovery_svg().unwrap();
        assert!(!xml.contains(URI));
        assert!(xml.contains(&key));
        let mut restored = Document::from_svg(&xml, "recovered", None).unwrap();
        restored
            .resolve_recovery_sources(|asked| {
                assert_eq!(asked, key);
                Ok(source.clone())
            })
            .unwrap();
        assert!(Arc::ptr_eq(&source, &restored.references[0].source));
        assert_eq!(restored.references[0].key(), key);
        assert_eq!(restored.offset, d.offset);
        assert_eq!(
            restored.images().unwrap()[0].corners,
            d.images().unwrap()[0].corners
        );
        assert!(!restored.to_svg().unwrap().contains(RECOVERY_OFFSET));
        let uid = d.shapes[0].uid;
        d.transform(&[0], crate::geom::translation(crate::geom::P::new(5., 10.)))
            .unwrap();
        assert_ne!(d.plan_rev(), rev);
        assert_eq!(d.shapes[0].uid, uid);
    }

    #[test]
    fn recovery_preserves_reference_placement_after_unsynced_hoop_change() {
        let mut d = Document::empty();
        d.add_reference(Arc::from(URI), 100., 60.).unwrap();
        let corners = d.images().unwrap()[0].corners;
        d.settings.hoop = (130., 180.);
        let xml = d.to_recovery_svg().unwrap();
        let mut recovered = Document::from_svg(&xml, "recovered", None).unwrap();
        recovered
            .resolve_recovery_sources(|_| Ok(Arc::from(URI)))
            .unwrap();
        assert_eq!(recovered.settings.hoop, d.settings.hoop);
        for (a, b) in recovered.images().unwrap()[0].corners.iter().zip(corners) {
            assert!((*a - b).len() < 0.01);
        }
    }

    #[test]
    fn reference_image_reorder_preserves_geometry_sources_and_artwork() {
        let mut d = Document::from_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path id="art" d="M0 0H10V10H0Z" fill="red"/></svg>"#, "art", None).unwrap();
        let a = d.add_reference(Arc::from(URI), 200., 100.).unwrap();
        let b = d
            .add_reference(Arc::from("data:image/png;base64,OTHER"), 50., 100.)
            .unwrap();
        let before = d.images().unwrap();
        let src = d.references.clone();
        let artwork = d.to_svg_without_references().unwrap();
        assert!(d.reorder_image(&a, &b, true).unwrap());
        let after = d.images().unwrap();
        assert_eq!(
            after.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec![b.as_str(), a.as_str()]
        );
        assert_eq!(after[1].corners, before[0].corners);
        assert_eq!(after[0].corners, before[1].corners);
        assert!(Arc::ptr_eq(&src, &d.references));
        assert_eq!(d.to_svg_without_references().unwrap(), artwork);
        assert!(!d.reorder_image(&a, &b, true).unwrap());
        let saved = d.to_svg().unwrap();
        let reopened = Document::from_svg(&saved, "art", None).unwrap();
        assert_eq!(
            reopened
                .images()
                .unwrap()
                .into_iter()
                .map(|i| i.id)
                .collect::<Vec<_>>(),
            vec![b, a]
        );
    }

    #[test]
    fn reference_images_placement_roundtrip_without_stitches_or_decoding() {
        use crate::geom::{P, scale_about, translation};
        let mut d = Document::empty();
        let id = d.add_reference(Arc::from(URI), 200., 100.).unwrap();
        let original = d.images().unwrap()[0].clone();
        assert!(original.bounds().center().len() < 0.001);
        d.transform_images(&[id.clone()], translation(P::new(40., 20.)))
            .unwrap();
        d.transform_images(&[id.clone()], scale_about(P::new(40., 20.), 2., 3.))
            .unwrap();
        let image = d.images().unwrap()[0].clone();
        assert!((image.bounds().width() - 400.).abs() < 0.001);
        assert!((image.bounds().height() - 300.).abs() < 0.001);
        assert_eq!(image.viewport, [200., 100.]);
        assert!(Arc::ptr_eq(&original.source.source, &image.source.source));
        d.image_flag(&[id.clone()], false, true).unwrap();
        d.image_flag(&[id.clone()], true, true).unwrap();
        let saved = d.to_svg().unwrap();
        let reopened = Document::from_svg(&saved, "test", None).unwrap();
        let restored = &reopened.images().unwrap()[0];
        assert!(restored.hidden && restored.locked);
        assert!((restored.bounds().width() - 400.).abs() < 0.001);
        assert!(
            (restored.bounds().center() - image.bounds().center()).len() < 0.001,
            "reopening preserves the reference position on the native hoop"
        );
        let mut reopened = reopened;
        let next = reopened.add_reference(Arc::from(URI), 10., 10.).unwrap();
        assert_ne!(
            next, id,
            "opening and importing again must not duplicate element ids"
        );
        let before = d.xml.clone();
        assert!(d.transform_images(&[id], [0.; 6]).is_err());
        assert_eq!(d.xml, before);
    }

    #[test]
    fn deleting_reference_releases_only_its_live_source_and_preserves_undo() {
        let mut d = Document::empty();
        let a = d.add_reference(Arc::from(URI), 20., 10.).unwrap();
        let b = d
            .add_reference(Arc::from("data:image/png;base64,OTHER"), 20., 10.)
            .unwrap();
        let snapshot = d.clone();
        d.delete_images(&[a]).unwrap();
        assert_eq!(d.references.len(), 1);
        assert_eq!(snapshot.references.len(), 2);
        assert_eq!(
            &*d.reference_source(&b).unwrap().unwrap().source,
            "data:image/png;base64,OTHER"
        );
        assert!(Arc::ptr_eq(
            &d.references[0].source,
            &snapshot.references[1].source
        ));
        assert!(!d.to_svg().unwrap().contains(URI));
        d.delete_images(&[b]).unwrap();
        assert!(d.references.is_empty());
        assert!(d.images().unwrap().is_empty());
    }

    #[test]
    fn imported_reference_is_below_existing_artwork_in_saved_svg() {
        let mut d = Document::from_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect id="art" width="10" height="10"/></svg>"#, "art", None).unwrap();
        d.add_reference(Arc::from(URI), 20., 10.).unwrap();
        let saved = d.to_svg().unwrap();
        assert!(saved.find("<image").unwrap() < saved.find("<rect").unwrap());
    }

    #[test]
    fn opaque_sources_roundtrip_with_placement_and_shared_storage() {
        let input = svg(URI);
        let mut d = Document::from_svg(&input, "test", None).unwrap();
        assert!(!d.xml.contains(URI));
        assert_eq!(d.references.len(), 1);
        assert_eq!(&*d.reference_source("photo").unwrap().unwrap().source, URI);
        assert!(d.references[0].embedded_raster);
        assert_eq!(&*d.references[0].source, URI);
        let snapshot = d.clone();
        assert!(Arc::ptr_eq(&snapshot.references, &d.references));
        assert_eq!(d.shapes.len(), 1);
        d.shapes[0].params.angle = Some(27.0);
        d.sync().unwrap();
        assert!(Arc::ptr_eq(&snapshot.references, &d.references));
        assert!(!d.xml.contains(URI));
        let saved = d.to_svg().unwrap();
        assert!(!saved.contains(SLOT));
        let before = crate::svg::parse_xml(&input).unwrap();
        let after = crate::svg::parse_xml(&saved).unwrap();
        fn find<'a, 'input>(doc: &'a roxmltree::Document<'input>) -> roxmltree::Node<'a, 'input> {
            doc.descendants()
                .find(|n| n.attribute("id") == Some("photo"))
                .unwrap()
        }
        let (a, b) = (find(&before), find(&after));
        for key in [
            "x",
            "y",
            "width",
            "height",
            "transform",
            "opacity",
            "preserveAspectRatio",
        ] {
            assert_eq!(a.attribute(key), b.attribute(key), "{key}");
        }
        for key in ["transform", "opacity", "visibility", "data-locked"] {
            assert_eq!(
                a.parent_element().unwrap().attribute(key),
                b.parent_element().unwrap().attribute(key)
            );
        }
        assert!(b.attribute("data-zigzag-reference").is_none());
        let reopened = Document::from_svg(&saved, "test", None).unwrap();
        assert_eq!(&*reopened.references[0].source, URI);
        assert_eq!(reopened.to_svg().unwrap(), saved);
    }

    #[test]
    fn images_never_contribute_to_a_stitch_plan_or_usvg_tree() {
        let input = svg(URI);
        let clean = reference_free_svg(&input).unwrap();
        let a = Document::from_svg(&input, "test", None).unwrap();
        let b = Document::from_svg(&clean, "test", None).unwrap();
        let plan =
            |d: &Document| crate::formats::plan::write(&d.plan(), &d.settings.export_options());
        assert_eq!(plan(&a), plan(&b));
        assert!(
            crate::svg::parse_tree(input.as_bytes())
                .unwrap()
                .node_by_id("photo")
                .is_none()
        );
        let image_only = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><image width="100" height="100" href="{URI}"/></svg>"#
        );
        let d = Document::from_svg(&image_only, "test", None).unwrap();
        assert!(d.shapes.is_empty());
        assert!(d.plan().blocks.is_empty());
        assert!(d.to_svg().unwrap().contains(URI));
    }

    #[test]
    fn all_image_sources_are_private_including_unsupported_and_external() {
        for source in [
            URI,
            "data:image/svg+xml;base64,SECRET_VECTOR",
            "https://example.invalid/private.png",
            "file:///private/photo.jpg",
            "relative.png",
        ] {
            let input = svg(source);
            let d = Document::from_svg(&input, "test", None).unwrap();
            assert!(!d.xml.contains(source));
            assert!(d.to_svg().unwrap().contains(source));
            let safe = d.to_svg_without_references().unwrap();
            assert!(!safe.contains(source));
            assert!(!safe.contains("<image"));
            assert!(!safe.contains(SLOT));
            assert_eq!(reference_free_svg(&safe).unwrap(), safe);
            let raw_safe = reference_free_svg(&input).unwrap();
            assert!(!raw_safe.contains(source));
            assert!(raw_safe.contains("id=\"art\""));
        }
        assert!(reference_free_svg("<svg><image href='secret'").is_err());
        let nested = r#"<svg><image href="secret"><image href="nested"/></image><filter><feImage href="other"/></filter></svg>"#;
        assert_eq!(
            reference_free_svg(nested).unwrap(),
            "<svg><filter></filter></svg>"
        );
    }

    #[test]
    fn placing_mixed_svg_keeps_vector_artwork_without_importing_reference_sources() {
        let mut d = Document::empty();
        let added = d
            .add_svg(&svg(URI), crate::document::Placement::default())
            .unwrap();
        assert!(!added.is_empty());
        assert!(d.references.is_empty());
        assert!(!d.to_svg().unwrap().contains(URI));
    }

    #[test]
    fn local_save_restores_sources_but_never_live_xml_and_slots_are_untrusted() {
        let mut d = Document::from_svg(&svg(URI), "test", None).unwrap();
        let path =
            std::env::temp_dir().join(format!("zigzag-reference-{}.svg", std::process::id()));
        d.save(Some(&path)).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(saved.contains(URI));
        assert!(!saved.contains(SLOT));
        assert!(!d.xml.contains(URI));
        let spoof = format!(r#"<svg><image {SLOT}="999" href="{URI}"/></svg>"#);
        let d = Document::from_svg(&spoof, "test", None).unwrap();
        assert!(d.to_svg().unwrap().contains(URI));
        assert!(!d.xml.contains("999"));
    }

    /// A photo, 60 by 40 mm in the middle of the hoop, of [`URI`].
    fn with_a_photo() -> (Document, usize) {
        use crate::params::Params;
        let mut d = Document::empty();
        let said = Params { angle: Some(30.0), spacing: Some(1.2), dark: Some(true), ..Params::default() };
        let i = d.add_photo(Arc::from(URI), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        (d, i)
    }

    fn frame(d: &Document, i: usize) -> crate::geom::Bounds {
        crate::svg::shapes_bounds(&d.shapes[i..=i])
    }

    /// A photo read back from a recovery file has its picture: the one
    /// read, not the key it was written as.
    #[test]
    fn a_recovered_photo_has_its_picture() {
        let (d, i) = with_a_photo();
        let source = d.references[0].source.clone();
        let xml = d.to_recovery_svg().unwrap();
        let mut back = Document::from_svg(&xml, "recovered", None).unwrap();
        back.resolve_recovery_sources(|_| Ok(source.clone())).unwrap();
        let photo = back.shapes[i].photo.as_ref().expect("a photo");
        assert!(Arc::ptr_eq(&photo.source, &source));
        assert_eq!(photo.key(), d.references[0].key());
        // (Its picture is the one it had: planned, it says what the
        // original says of it, and nothing of a picture not in the design.)
        let (was, now) = (d.plan(), back.plan());
        assert_eq!(now.notes, was.notes);
        assert!(!format!("{:?}", now.notes).contains("isn't one kept"), "{:?}", now.notes);
    }

    /// Artwork whose layer is called "Photo" (as many are) isn't a photo:
    /// it sews as it did before photos were objects, with nothing said.
    #[test]
    fn a_layer_called_photo_is_not_a_photo() {
        let svg = |name: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40"><g id="{name}"><rect x="5" y="5" width="40" height="25" fill="#336699"/><path d="M5 35 L45 35" stroke="#336699" fill="none"/></g></svg>"##
            )
        };
        let photo = Document::from_svg(&svg("Photo"), "t", None).unwrap();
        let art = Document::from_svg(&svg("Art"), "t", None).unwrap();
        assert!(photo.shapes.iter().all(|s| s.params.kind.is_none() && s.photo.is_none()));
        let (a, b) = (photo.plan(), art.plan());
        assert!(a.notes.is_empty(), "{:?}", a.notes);
        assert_eq!(a.stitch_count(), b.stitch_count());
        // Saved and read back, still not one.
        let again = Document::from_svg(&photo.to_svg().unwrap(), "t", None).unwrap();
        assert!(again.shapes.iter().all(|s| s.params.kind.is_none()));
    }

    #[test]
    fn a_photo_is_a_frame_that_keeps_its_picture_in_the_file() {
        use crate::params::Kind;
        let (d, i) = with_a_photo();
        let s = &d.shapes[i];
        assert_eq!(s.params.kind, Some(Kind::Photo));
        assert_eq!((s.params.angle, s.params.spacing, s.params.dark), (Some(30.0), Some(1.2), Some(true)));
        assert_eq!(s.color, [0x1d, 0x22, 0x38]);
        assert_eq!(&*s.photo.as_ref().unwrap().source, URI);
        let b = frame(&d, i);
        assert!((b.width() - 600.).abs() < 0.01 && (b.height() - 400.).abs() < 0.01, "{b:?}");
        assert!(b.center().len() < 0.01, "{b:?}");
        // Its picture isn't a reference image: nothing draws or places it.
        assert!(d.images().unwrap().is_empty());

        // Saved, the picture is in the file once, and it opens as it was.
        let saved = d.to_svg().unwrap();
        assert_eq!(saved.matches(URI).count(), 1, "{saved}");
        let again = Document::from_svg(&saved, "test", None).unwrap();
        assert_eq!(again.shapes.len(), 1);
        let t = &again.shapes[0];
        assert_eq!(t.params.kind, Some(Kind::Photo));
        assert_eq!((t.params.angle, t.params.spacing, t.params.dark), (Some(30.0), Some(1.2), Some(true)));
        assert_eq!(&*t.photo.as_ref().unwrap().source, URI);
        let c = frame(&again, 0);
        assert!((c.width() - 600.).abs() < 0.01 && (c.height() - 400.).abs() < 0.01, "{c:?}");
        // And saved again it's the same file.
        assert_eq!(again.to_svg().unwrap(), saved);
    }

    #[test]
    fn a_photo_resized_turned_or_set_otherwise_still_has_its_picture() {
        use crate::geom::{P, rotate_about, scale_about};
        let (mut d, i) = with_a_photo();
        let key = d.shapes[i].photo.as_ref().unwrap().key().to_string();
        d.transform(&[i], scale_about(P::new(0., 0.), 1.5, 1.5)).unwrap();
        d.transform(&[i], rotate_about(P::new(0., 0.), 90.)).unwrap();
        d.shapes[i].params.spacing = Some(2.0);
        d.sync().unwrap();
        let s = &d.shapes[i];
        // (The same picture, by its key: what a cache of it goes by.)
        assert_eq!(s.photo.as_ref().unwrap().key(), key);
        assert_eq!(s.params.spacing, Some(2.0));
        let b = frame(&d, i);
        assert!((b.width() - 600.).abs() < 0.01 && (b.height() - 900.).abs() < 0.01, "{b:?}");
        let again = Document::from_svg(&d.to_svg().unwrap(), "test", None).unwrap();
        assert_eq!(&*again.shapes[0].photo.as_ref().unwrap().source, URI);
        assert_eq!(again.shapes[0].params.spacing, Some(2.0));
    }

    /// The picture each photo in a document is of, front to back.
    fn photos_of(d: &Document) -> Vec<String> {
        d.shapes.iter().filter_map(|s| s.photo.as_ref().map(|p| p.source.to_string())).collect()
    }

    #[test]
    fn a_picture_placed_twice_is_kept_once() {
        use crate::params::Params;
        let (mut d, _) = with_a_photo();
        d.add_photo(Arc::from(URI), (30., 20.), (50., 0.), &Params::default(), [0, 0, 0]).unwrap();
        assert_eq!(photos_of(&d), vec![URI, URI]);
        assert_eq!(d.references.len(), 1);
        let (a, b) = (d.shapes[0].photo.clone().unwrap(), d.shapes[1].photo.clone().unwrap());
        assert_eq!(a.key(), b.key(), "one picture, decoded once");
        let saved = d.to_svg().unwrap();
        assert_eq!(saved.matches(URI).count(), 1, "{saved}");
        assert_eq!(photos_of(&Document::from_svg(&saved, "t", None).unwrap()), vec![URI, URI]);
        // Another picture is another.
        d.add_photo(Arc::from(OTHER), (30., 20.), (-50., 0.), &Params::default(), [0, 0, 0]).unwrap();
        assert_eq!(d.references.len(), 2);
        assert_eq!(photos_of(&d), vec![URI, URI, OTHER]);
    }

    #[test]
    fn a_photo_pasted_into_another_design_takes_its_picture_with_it() {
        use crate::params::Params;
        let (mut from, i) = with_a_photo();
        let copied = from.copy(&[i]).unwrap();
        // A design with a photo of its own, by the same id the copied one's
        // picture has where it came from (both designs are new).
        let mut into = Document::empty();
        into.add_photo(Arc::from(OTHER), (30., 20.), (0., 50.), &Params::default(), [0, 0, 0]).unwrap();
        let new = into.paste(&copied, crate::geom::P::new(0., 0.)).unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(photos_of(&into), vec![OTHER, URI], "each its own picture");
        assert_eq!(into.shapes[new[0]].params.kind, Some(crate::params::Kind::Photo));
        assert_eq!(into.shapes[new[0]].params.spacing, Some(1.2), "with its settings");
        // Kept in the file, each once.
        let saved = into.to_svg().unwrap();
        assert_eq!((saved.matches(URI).count(), saved.matches(OTHER).count()), (1, 1), "{saved}");
        assert_eq!(photos_of(&Document::from_svg(&saved, "t", None).unwrap()), vec![OTHER, URI]);
        // Pasted again there, or back where it came from: the picture
        // that design has already.
        into.paste(&copied, crate::geom::P::new(50., 0.)).unwrap();
        assert_eq!(into.references.len(), 2);
        assert_eq!(photos_of(&into), vec![OTHER, URI, URI]);
        from.paste(&copied, crate::geom::P::new(50., 0.)).unwrap();
        assert_eq!(from.references.len(), 1);
        assert_eq!(photos_of(&from), vec![URI, URI]);
    }

    #[test]
    fn a_copy_of_a_photo_shares_its_picture_and_a_deleted_photos_isnt_saved() {
        let (mut d, i) = with_a_photo();
        let copy = d.duplicate(&[i], crate::geom::P::new(100., 0.)).unwrap();
        assert_eq!(copy.len(), 1);
        assert_eq!(d.references.len(), 1);
        let (a, b) = (d.shapes[i].photo.clone().unwrap(), d.shapes[copy[0]].photo.clone().unwrap());
        assert_eq!(a.key(), b.key());
        assert_eq!(d.to_svg().unwrap().matches(URI).count(), 1);

        // One deleted: the other still has it.
        d.delete(copy[0]).unwrap();
        assert_eq!(d.to_svg().unwrap().matches(URI).count(), 1);
        // Both deleted: the picture isn't written any more, nor the
        // `<defs>` it was in. An undo still finds it.
        let before = d.clone();
        d.delete(0).unwrap();
        let saved = d.to_svg().unwrap();
        assert!(!saved.contains(URI) && !saved.contains("<defs"), "{saved}");
        assert!(Document::from_svg(&saved, "test", None).unwrap().references.is_empty());
        assert_eq!(&*before.shapes[0].photo.as_ref().unwrap().source, URI);
    }

    #[test]
    fn a_photo_shared_without_its_picture_gets_it_back_from_the_local_copy() {
        use crate::params::Kind;
        let (mut local, _) = with_a_photo();
        let id = local.add_reference(Arc::from("data:image/png;base64,OTHER"), 20., 10.).unwrap();
        assert_eq!(local.images().unwrap().len(), 1);
        // What's shared has no images: the frame is there, with nothing
        // to sew from.
        let shared = local.to_svg_without_references().unwrap();
        assert!(!shared.contains(URI) && !shared.contains("OTHER"));
        let mut incoming = Document::from_svg(&shared, "test", None).unwrap();
        let photo = |d: &Document| d.shapes.iter().position(|s| s.params.kind == Some(Kind::Photo)).unwrap();
        assert!(incoming.shapes[photo(&incoming)].photo.is_none());
        // Merged with the local copy, it has its picture again, and the
        // reference image is placed as it was.
        incoming.merge_references_from(&local).unwrap();
        incoming.sync().unwrap();
        let again = Document::from_svg(&incoming.to_svg().unwrap(), "test", None).unwrap();
        assert_eq!(&*again.shapes[photo(&again)].photo.as_ref().unwrap().source, URI);
        let placed = again.images().unwrap();
        assert_eq!(placed.len(), 1);
        assert_eq!(&*placed[0].source.source, "data:image/png;base64,OTHER");
        let _ = id;
    }

    #[test]
    fn a_photo_made_manual_stitches_is_its_needle_points_where_it_was() {
        use crate::geom::{P, rotate_about, scale_about};
        use crate::params::Kind;
        use base64::Engine;
        // A picture dark at its left, as a design keeps it: sewn 60 by
        // 40 mm, under a square and over another, grouped, turned and
        // made bigger.
        let png = vectorcraft_trace::Raster::from_fn(120, 80, |x, _| {
            let v = if x < 60 { 20 } else { 240 };
            [v, v, v, 255]
        })
        .encode_png();
        let uri: Arc<str> = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)).into();
        let square = |x: f64| vec![P::new(x, 300.), P::new(x + 50., 300.), P::new(x + 50., 350.), P::new(x, 350.)];
        let mut d = Document::empty();
        d.add_drawing(&square(0.), true, [200, 0, 0], Kind::Fill).unwrap();
        let said = crate::photo::FlashOptions { remove_background: false, ..Default::default() }.params();
        let i = d.add_photo(uri.clone(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        d.add_drawing(&square(100.), true, [0, 0, 200], Kind::Fill).unwrap();
        d.group(&[i]).unwrap();
        d.transform(&[i], rotate_about(P::new(0., 0.), 90.)).unwrap();
        d.transform(&[i], scale_about(P::new(0., 0.), 1.5, 1.5)).unwrap();
        d.shapes[i].params.trim = Some(true);
        d.sync().unwrap();
        let uid = d.shapes[i].uid;
        let was = d.plan();
        let stitches = |plan: &crate::design::Design, i: usize| -> Vec<P> { plan.shape_stitches(i).into_iter().flatten().collect() };
        let photo = stitches(&was, i);
        assert!(photo.len() > 3000, "{}", photo.len());

        let j = d.photo_to_manual(i).unwrap();
        // The same object, in the same place between the two squares: now
        // a line of manual stitches, its picture let go.
        assert_eq!((j, d.shapes.len()), (i, 3));
        let s = &d.shapes[j];
        assert_eq!((s.uid, s.params.kind, s.color), (uid, Some(Kind::Manual), [0x1d, 0x22, 0x38]));
        assert!(s.photo.is_none() && s.params.spacing.is_none());
        assert_eq!(s.params.trim, Some(true), "what the thread does after it stays");
        assert!(matches!(&s.geometry, crate::svg::Geometry::Stroke { lines, .. } if lines.len() == 1 && !lines[0].1));
        // Sewn, they're the stitches the photo had, each where it was.
        let now = d.plan();
        assert!(now.notes.is_empty(), "{:?}", now.notes);
        let manual = stitches(&now, j);
        assert_eq!(manual.len(), photo.len());
        let off = manual.iter().zip(&photo).map(|(a, b)| a.dist(*b)).fold(0.0, f64::max);
        assert!(off < 0.6, "{off}");
        // Saved, the picture isn't in the file any more; reopened, the
        // stitches are as they were.
        let saved = d.to_svg().unwrap();
        assert!(!saved.contains("base64") && !saved.contains(PHOTO), "{}", &saved[..saved.len().min(600)]);
        let again = Document::from_svg(&saved, "test", None).unwrap();
        assert_eq!(again.shapes[j].params.kind, Some(Kind::Manual));
        assert_eq!(stitches(&again.plan(), j).len(), photo.len());
        // Made bigger now, its stitches are further apart, not more: it's
        // no longer sewn anew.
        d.transform(&[j], scale_about(P::new(0., 0.), 2.0, 2.0)).unwrap();
        assert_eq!(stitches(&d.plan(), j).len(), photo.len());
        // Only a photo can be made so.
        assert!(d.photo_to_manual(0).is_err());

        // A photo sewn in several lines (two subjects, its background
        // left bare) is as many lines of manual stitches, the thread cut
        // between them as it was.
        let png = vectorcraft_trace::Raster::from_fn(200, 100, |x, y| {
            let from = |cx: f64, cy: f64| (x as f64 - cx).hypot(y as f64 - cy);
            if from(50.0, 50.0) < 30.0 || from(150.0, 50.0) < 30.0 { [40, 36, 30, 255] } else { [240, 238, 232, 255] }
        })
        .encode_png();
        let uri: Arc<str> = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)).into();
        let mut d = Document::empty();
        let said = crate::photo::FlashOptions { remove_background: true, ..Default::default() }.params();
        let i = d.add_photo(uri, (80., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        let was = d.plan();
        let (photo, cuts) = (stitches(&was, i), was.trim_count());
        assert!(cuts >= 1 && photo.len() > 500, "{cuts} {}", photo.len());
        let j = d.photo_to_manual(i).unwrap();
        let crate::svg::Geometry::Stroke { lines, .. } = &d.shapes[j].geometry else { panic!("not a line") };
        assert_eq!(lines.len(), cuts + 1);
        let now = d.plan();
        assert_eq!((stitches(&now, j).len(), now.trim_count()), (photo.len(), cuts));
    }

    #[test]
    fn a_photo_needs_a_picture_thats_in_the_design() {
        let mut d = Document::empty();
        let p = crate::params::Params::default();
        assert!(d.add_photo(Arc::from("photos/me.jpg"), (60., 40.), (0., 0.), &p, [0; 3]).is_err());
        assert!(d.add_photo(Arc::from(URI), (0., 40.), (0., 0.), &p, [0; 3]).is_err());
        assert!(d.shapes.is_empty() && d.references.is_empty());
    }

    #[test]
    fn recovery_preserves_off_center_coordinates_without_references() {
        use crate::geom::P;
        use crate::params::Kind;
        let mut d = Document::empty();
        let rect = vec![
            P::new(100.0, 50.0),
            P::new(300.0, 50.0),
            P::new(300.0, 150.0),
            P::new(100.0, 150.0),
        ];
        d.add_drawing(&rect, true, [20, 40, 200], Kind::Fill).unwrap();
        let before = crate::svg::shapes_bounds(&d.shapes);
        let xml = d.to_recovery_svg().unwrap();
        let mut reopened = Document::from_svg(&xml, "test", None).unwrap();
        reopened.resolve_recovery_sources(|_| unreachable!()).unwrap();
        let after = crate::svg::shapes_bounds(&reopened.shapes);
        assert!((after.min.x - before.min.x).abs() < 0.5 && (after.min.y - before.min.y).abs() < 0.5, "{before:?} -> {after:?}");
        assert!((after.max.x - before.max.x).abs() < 0.5 && (after.max.y - before.max.y).abs() < 0.5, "{before:?} -> {after:?}");
    }

    #[test]
    fn photo_to_manual_preserves_edited_stitches_and_sibling_stroke() {
        use crate::geom::P;
        use base64::Engine;
        let png = vectorcraft_trace::Raster::from_fn(40, 40, |_, _| [40, 40, 40, 255]).encode_png();
        let uri: Arc<str> = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        )
        .into();
        let mut d = Document::empty();
        let said = crate::photo::FlashOptions { remove_background: false, ..Default::default() }.params();
        let i = d.add_photo(uri, (40., 40.), (0., 0.), &said, [20, 20, 20]).unwrap();
        d.add_outline(&[i], crate::params::Kind::Run, 1.5, Some([200, 0, 0])).unwrap();
        assert_eq!(d.shapes.len(), 2);
        let edited = vec![vec![P::new(-100., -100.), P::new(0., 0.), P::new(100., 100.)]];
        d.set_stitches(i, crate::edited::Stitches::new(&edited));
        let j = d.photo_to_manual(i).unwrap();
        assert_eq!(d.shapes.len(), 2, "sibling outline preserved");
        assert!(d.shapes.iter().any(|s| s.part == crate::svg::Part::Stroke && s.color == [200, 0, 0]));
        let plan = d.plan();
        let pts: Vec<P> = plan.shape_stitches(j).into_iter().flatten().collect();
        assert_eq!(pts.len(), edited[0].len(), "{pts:?}");
        for (a, b) in pts.iter().zip(&edited[0]) {
            assert!(a.dist(*b) < 1.0, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn add_photo_handles_self_closing_svg_and_single_quoted_picture_attrs() {
        let mut d = Document::from_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"/>"#,
            "empty",
            None,
        )
        .unwrap();
        let i = d
            .add_photo(Arc::from(URI), (40., 30.), (0., 0.), &crate::params::Params::default(), [10, 20, 30])
            .unwrap();
        assert_eq!(d.shapes[i].params.kind, Some(crate::params::Kind::Photo));
        assert_eq!(d.shapes[i].photo.as_ref().map(|p| p.source.as_ref()), Some(URI));

        let frag = r#"<path id='p1' data-zigzag-photo='tl-photo-0' d='M0 0 L10 0 L10 10 Z'/>"#;
        assert_eq!(pictures_in(frag), vec!["tl-photo-0"]);
        let mut map = std::collections::HashMap::new();
        map.insert("tl-photo-0".into(), "tl-photo-9".into());
        assert_eq!(
            rename_pictures(frag, &map),
            r#"<path id='p1' data-zigzag-photo='tl-photo-9' d='M0 0 L10 0 L10 10 Z'/>"#
        );
    }
}
