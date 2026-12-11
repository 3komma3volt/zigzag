//! ZigZag's editor for the web: the engine's document, planner and
//! writers behind a small API the page calls. Lengths cross the boundary in millimetres
//! (+y down, the hoop's center at 0, 0); the engine's own unit is 0.1 mm.

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use zigzag::checks;
use zigzag::design::{Design, PlanCache};
use zigzag::document::lettering::TextSpec;
use zigzag::document::{Document, Placement};
use zigzag::geom::{Bounds, FillRule, P};
use zigzag::params::{Fabric, Kind, Params};
use zigzag::recolor;
use zigzag::svg::{Geometry, Part, Shape};

const MM: f64 = 10.0;
const UNDO_MOST: usize = 60;

fn err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&format!("{e:#}"))
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn parse_hex(v: &str) -> Option<[u8; 3]> {
    zigzag::params::parse_hex(v.trim_start_matches('#'))
}

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

/// Add a font (TTF/OTF bytes) lettering can use. Returns the faces added.
#[wasm_bindgen]
pub fn add_font(data: Vec<u8>) -> usize {
    zigzag::svg::add_font_data(data)
}

/// The font families lettering can use, as a JSON list.
#[wasm_bindgen]
pub fn font_families() -> String {
    json!(zigzag::document::lettering::font_families()).to_string()
}

/// The fabric presets, as JSON: `[{id, name}]`.
#[wasm_bindgen]
pub fn fabrics() -> String {
    let v: Vec<Value> = zigzag::params::FABRICS
        .iter()
        .map(|f| json!({"id": f.id, "name": f.name}))
        .collect();
    json!(v).to_string()
}

/// The makers' thread charts, as JSON: `[{id, title, count}]`. The three
/// the formats carry (Madeira Polyneon, Brother, Janome), then the library's.
#[wasm_bindgen]
pub fn thread_charts() -> String {
    use zigzag::formats::{jef_data::JEF_PALETTE, madeira_data::MADEIRA_POLYNEON, pec_data::PEC_PALETTE, thread_library};
    let mut v = vec![
        json!({"id": "madeira-polyneon", "title": "Madeira Polyneon", "count": MADEIRA_POLYNEON.len()}),
        json!({"id": "brother", "title": "Brother", "count": PEC_PALETTE.len() - 1}),
        json!({"id": "janome", "title": "Janome", "count": JEF_PALETTE.len() - 1}),
    ];
    v.extend(thread_library::lines().iter().map(|l| json!({"id": l.id, "title": l.title, "count": l.threads.len()})));
    json!(v).to_string()
}

/// One chart's threads: number, name, color.
fn chart_threads(id: &str) -> Vec<(String, String, [u8; 3])> {
    use zigzag::formats::{charts, jef_data::JEF_PALETTE, madeira_data::MADEIRA_POLYNEON, pec_data::PEC_PALETTE, thread_library};
    match id {
        "madeira-polyneon" => MADEIRA_POLYNEON
            .iter()
            .map(|&(r, g, b, n)| (n.to_string(), thread_library::madeira_polyneon_name(n).unwrap_or("").to_string(), [r, g, b]))
            .collect(),
        "brother" => PEC_PALETTE
            .iter()
            .skip(1)
            .map(|&(r, g, b, name)| (charts::brother_number([r, g, b]).unwrap_or("").to_string(), name.to_string(), [r, g, b]))
            .collect(),
        "janome" => JEF_PALETTE.iter().skip(1).map(|&(r, g, b, name, n)| (n.to_string(), name.to_string(), [r, g, b])).collect(),
        _ => thread_library::by_id(id)
            .map(|(_, l)| l.threads.iter().map(|t| (t.number.to_string(), t.name.to_string(), t.rgb)).collect())
            .unwrap_or_default(),
    }
}

/// One chart's threads, a line each: number, name, rrggbb (tab between).
#[wasm_bindgen]
pub fn thread_chart(id: &str) -> String {
    let mut out = String::new();
    for (n, name, c) in chart_threads(id) {
        out.push_str(&format!("{n}\t{name}\t{:02x}{:02x}{:02x}\n", c[0], c[1], c[2]));
    }
    out
}

#[wasm_bindgen]
pub struct Studio {
    doc: Document,
    design: Option<Design>,
    cache: PlanCache,
    undo: Vec<Document>,
    redo: Vec<Document>,
}

fn shape_bounds(s: &Shape) -> Bounds {
    let mut b = Bounds::empty();
    match &s.geometry {
        Geometry::Fill { rings, .. } => rings.iter().flatten().for_each(|p| b.add(*p)),
        Geometry::Stroke { lines, width } => {
            let h = width / 2.0;
            for (l, _) in lines {
                for p in l {
                    b.add(P::new(p.x - h, p.y - h));
                    b.add(P::new(p.x + h, p.y + h));
                }
            }
        }
    }
    b
}

fn inside(rings: &[Vec<P>], rule: FillRule, q: P) -> bool {
    let mut wind = 0i32;
    let mut cross = 0u32;
    for r in rings {
        let n = r.len();
        for i in 0..n {
            let (a, b) = (r[i], r[(i + 1) % n]);
            if (a.y <= q.y) != (b.y <= q.y) {
                let x = a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if x > q.x {
                    cross += 1;
                    wind += if b.y > a.y { 1 } else { -1 };
                }
            }
        }
    }
    match rule {
        FillRule::NonZero => wind != 0,
        FillRule::EvenOdd => cross % 2 == 1,
    }
}

fn seg_dist(q: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((q.x - a.x) * dx + (q.y - a.y) * dy) / l2).clamp(0.0, 1.0) };
    ((q.x - a.x - t * dx).powi(2) + (q.y - a.y - t * dy).powi(2)).sqrt()
}

fn default_kind(s: &Shape) -> Kind {
    s.params.kind.unwrap_or(match s.part {
        Part::Fill => Kind::Fill,
        Part::Stroke => Kind::Satin,
    })
}

impl Studio {
    fn checkpoint(&mut self) {
        self.undo.push(self.doc.clone());
        if self.undo.len() > UNDO_MOST {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.design = None;
    }

    /// Run an edit as one undo step; a failed edit leaves the document as it was.
    fn edit<R>(&mut self, f: impl FnOnce(&mut Document) -> anyhow::Result<R>) -> Result<R, JsError> {
        let before = self.doc.clone();
        match f(&mut self.doc) {
            Ok(r) => {
                self.undo.push(before);
                if self.undo.len() > UNDO_MOST {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.changed();
                Ok(r)
            }
            Err(e) => {
                self.doc = before;
                Err(err(e))
            }
        }
    }

    fn design(&mut self) -> &Design {
        if self.design.is_none() {
            self.design = Some(self.doc.plan_cached(&mut self.cache));
        }
        self.design.as_ref().unwrap()
    }

    fn idx(&self, indices: &[u32]) -> Vec<usize> {
        indices.iter().map(|&i| i as usize).filter(|&i| i < self.doc.shapes.len()).collect()
    }
}

#[wasm_bindgen]
impl Studio {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Studio {
        Studio {
            doc: Document::empty(),
            design: None,
            cache: PlanCache::default(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Start over with an empty document (one undo step).
    pub fn clear(&mut self) {
        self.checkpoint();
        let hoop = self.doc.settings.hoop;
        self.doc = Document::empty();
        self.doc.settings.hoop = hoop;
        self.changed();
    }

    /// Open a file's bytes as the document: an SVG, a machine file
    /// (PES, PEC, DST, EXP, JEF, VP3) or an image to trace.
    pub fn open(&mut self, bytes: &[u8], file_name: &str) -> Result<(), JsError> {
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), e.to_ascii_lowercase()),
            None => (file_name.to_string(), String::new()),
        };
        let doc = if zigzag::formats::READABLE_FORMATS.contains(&ext.as_str()) {
            let file = zigzag::formats::read::read_stitch_file(bytes, &ext).map_err(err)?;
            // (Sewn as it came, as `Document::open` has it: its stitches
            // aren't merged to the usual shortest.)
            Document::from_svg(&zigzag::formats::read::to_svg(&file), &stem, None).map(|mut d| {
                d.settings.min_stitch_mm = *zigzag::document::MIN_STITCH_MM.start();
                d
            })
        } else if zigzag::trace::is_image(&ext) {
            let t = zigzag::trace::trace_bytes(bytes, &zigzag::trace::TraceOptions::default())
                .map_err(err)?;
            Document::from_svg(&t.svg, &stem, None)
        } else {
            let xml = std::str::from_utf8(bytes)
                .map_err(|_| JsError::new("ZigZag opens SVG, images to trace, and PES, PEC, DST, EXP, JEF and VP3 machine files"))?;
            let doc = Document::from_svg(xml, &stem, None).map_err(err)?;
            // An SVG that's only a picture (a PNG or JPEG wrapped in one):
            // there's nothing to sew in it, so the picture is traced.
            let picture = doc.shapes.is_empty().then(|| {
                doc.references.iter().find_map(|r| {
                    use base64::Engine;
                    let data = zigzag::document::references::embedded_raster_data(&r.source)?;
                    let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
                    base64::engine::general_purpose::STANDARD.decode(clean).ok()
                })
            }).flatten();
            match picture {
                Some(bytes) => {
                    let t = zigzag::trace::trace_bytes(&bytes, &zigzag::trace::TraceOptions::default())
                        .map_err(err)?;
                    Document::from_svg(&t.svg, &stem, None)
                }
                None if doc.shapes.is_empty() => {
                    return Err(JsError::new("Nothing in this SVG can be sewn: it has no shapes with a fill or a stroke"));
                }
                None => Ok(doc),
            }
        }
        .map_err(err)?;
        self.checkpoint();
        self.doc = doc;
        self.changed();
        Ok(())
    }

    /// Add SVG artwork, centered at (`cx`, `cy`) mm; `width` mm wide if > 0.
    /// Returns the new objects' indices.
    pub fn add_svg(&mut self, svg: &str, cx: f64, cy: f64, width: f64) -> Result<Vec<u32>, JsError> {
        let place = Placement {
            center_mm: Some((cx, cy)),
            width_mm: (width > 0.0).then_some(width),
            height_mm: None,
        };
        let added = self.edit(|d| d.add_svg(svg, place))?;
        Ok(added.into_iter().map(|i| i as u32).collect())
    }

    /// Add lettering centered at (`cx`, `cy`) mm. Returns its index.
    pub fn add_text(
        &mut self,
        text: &str,
        font: &str,
        size_mm: f64,
        kind: &str,
        color: &str,
        cx: f64,
        cy: f64,
    ) -> Result<u32, JsError> {
        let mut spec = TextSpec { text: text.to_string(), size_mm, ..TextSpec::default() };
        if !font.is_empty() {
            spec.font = font.to_string();
        }
        spec.bold = false;
        if let Some(k) = Kind::parse(kind) {
            spec.kind = k;
        }
        if let Some(c) = parse_hex(color) {
            spec.color = c;
        }
        let i = self.edit(|d| d.add_lettering(&spec, (cx, cy)))?;
        Ok(i as u32)
    }

    /// Change a lettering object's text, font or size (`{text, font, size}`, each optional).
    pub fn set_text(&mut self, index: u32, json: &str) -> Result<(), JsError> {
        let v: Value = serde_json::from_str(json).map_err(err)?;
        let i = index as usize;
        let mut spec = self.doc.lettering(i).ok_or_else(|| JsError::new("that object isn't lettering"))?;
        if let Some(t) = v.get("text").and_then(Value::as_str) {
            spec.text = t.to_string();
        }
        if let Some(f) = v.get("font").and_then(Value::as_str) {
            spec.font = f.to_string();
        }
        if let Some(s) = v.get("size").and_then(Value::as_f64) {
            spec.size_mm = s.clamp(2.0, 200.0);
        }
        self.edit(|d| d.set_lettering(i, &spec))
    }

    /// The objects, in layer order (first is at the bottom), as JSON.
    pub fn shapes(&self) -> String {
        let names = zigzag::svg::display_names(&self.doc.shapes);
        let fabric = self.doc.settings.fabric();
        let out: Vec<Value> = self
            .doc
            .shapes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let b = shape_bounds(s);
                let p = &s.params;
                let kind = default_kind(s);
                let text = self.doc.lettering(i).map(|t| {
                    json!({"text": t.text, "font": t.font, "size": t.size_mm})
                });
                let (spacing, len) = match kind {
                    Kind::Satin => (p.satin_spacing(&fabric), 0.0),
                    Kind::Run | Kind::Blanket => (0.0, p.run_len(&fabric)),
                    Kind::Contour => (p.contour_spacing(), p.run_len(&fabric)),
                    Kind::Meander => (p.meander_spacing(), p.run_len(&fabric)),
                    Kind::Ripple => (p.ripple_spacing(), p.run_len(&fabric)),
                    _ => (p.fill_spacing(&fabric), p.fill_len(&fabric)),
                };
                json!({
                    "i": i,
                    "uid": s.uid,
                    "name": names.get(i).cloned().unwrap_or_default(),
                    "part": match s.part { Part::Fill => "fill", Part::Stroke => "stroke" },
                    "kind": kind.name(),
                    "color": hex(s.color),
                    "bounds": [b.min.x / MM, b.min.y / MM, b.max.x / MM, b.max.y / MM],
                    "hidden": p.hidden(),
                    "locked": p.locked(),
                    "angle": p.fill_angle(),
                    "spacing": spacing,
                    "len": len,
                    "pull": match kind { Kind::Satin => p.satin_pull(&fabric), _ => p.fill_pull(&fabric) },
                    "underlay": match kind { Kind::Satin => p.underlay_on(), _ => p.fill_underlay_on() },
                    "repeats": p.run_repeats(),
                    "width": match &s.geometry {
                        Geometry::Stroke { width, .. } => p.width.unwrap_or(width / MM),
                        _ => p.width.unwrap_or(0.0),
                    },
                    "geom": match &s.geometry { Geometry::Fill { .. } => "fill", Geometry::Stroke { .. } => "stroke" },
                    "evenodd": matches!(&s.geometry, Geometry::Fill { rule: FillRule::EvenOdd, .. }),
                    "gw": match &s.geometry { Geometry::Stroke { width, .. } => width / MM, _ => 0.0 },
                    "trim": p.trim.unwrap_or(false),
                    "stop": p.stop.unwrap_or(false),
                    "text": text,
                    "tokens": p.tokens().join(" "),
                })
            })
            .collect();
        json!(out).to_string()
    }

    /// Every object's outline, flattened: x, y pairs in mm.
    /// [`Studio::outline_index`] says which points are whose.
    pub fn outlines(&self) -> Vec<f32> {
        let mut out = Vec::new();
        for s in &self.doc.shapes {
            let mut put = |l: &[P]| l.iter().for_each(|p| out.extend([(p.x / MM) as f32, (p.y / MM) as f32]));
            match &s.geometry {
                Geometry::Fill { rings, .. } => rings.iter().for_each(|r| put(r)),
                Geometry::Stroke { lines, .. } => lines.iter().for_each(|(l, _)| put(l)),
            }
        }
        out
    }

    /// For each outline line: object index, first point, point count, closed (1/0).
    pub fn outline_index(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let mut at = 0u32;
        for (i, s) in self.doc.shapes.iter().enumerate() {
            let mut put = |n: usize, closed: bool| {
                out.extend([i as u32, at, n as u32, closed as u32]);
                at += n as u32;
            };
            match &s.geometry {
                Geometry::Fill { rings, .. } => rings.iter().for_each(|r| put(r.len(), true)),
                Geometry::Stroke { lines, .. } => lines.iter().for_each(|(l, c)| put(l.len(), *c)),
            }
        }
        out
    }

    /// The topmost object at (`x`, `y`) mm, within `tol` mm of a line; -1 if none.
    pub fn hit(&self, x: f64, y: f64, tol: f64) -> i32 {
        let q = P::new(x * MM, y * MM);
        let tol = tol * MM;
        for (i, s) in self.doc.shapes.iter().enumerate().rev() {
            if s.params.hidden() || s.params.locked() {
                continue;
            }
            let b = shape_bounds(s);
            if q.x < b.min.x - tol || q.x > b.max.x + tol || q.y < b.min.y - tol || q.y > b.max.y + tol {
                continue;
            }
            let on = match &s.geometry {
                Geometry::Fill { rings, rule } => {
                    inside(rings, *rule, q)
                        || rings.iter().any(|r| {
                            (0..r.len()).any(|k| seg_dist(q, r[k], r[(k + 1) % r.len()]) <= tol)
                        })
                }
                Geometry::Stroke { lines, width } => {
                    let reach = tol + width / 2.0;
                    lines.iter().any(|(l, closed)| {
                        l.windows(2).any(|w| seg_dist(q, w[0], w[1]) <= reach)
                            || (*closed && l.len() > 2 && seg_dist(q, l[l.len() - 1], l[0]) <= reach)
                    })
                }
            };
            if on {
                return i as i32;
            }
        }
        -1
    }

    /// Plan the stitches (if the document changed) and summarize them as JSON.
    pub fn plan(&mut self) -> String {
        let hoop = self.doc.settings.hoop;
        let cloth = self.doc.settings.cloth;
        let opt = self.doc.plan_options();
        self.design();
        let d = self.design.as_ref().unwrap();
        let b = d.bounds();
        let mut trims = 0usize;
        let mut length = 0.0f64;
        let blocks: Vec<Value> = d
            .blocks
            .iter()
            .map(|bl| {
                let mut n = 0usize;
                for r in &bl.runs {
                    n += r.pts.len();
                    trims += r.trim_before as usize;
                    length += r.pts.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
                }
                json!({"color": hex(bl.color), "stitches": n})
            })
            .collect();
        let issues: Vec<Value> = checks::check(&self.doc.shapes, d, &opt, Some(hoop), cloth)
            .into_iter()
            .map(|i| {
                json!({
                    "shape": i.shape,
                    "level": match i.level {
                        checks::Level::Info => "info",
                        checks::Level::Warning => "warning",
                        checks::Level::Error => "error",
                    },
                    "brief": checks::brief(&i.message),
                    "message": i.message,
                })
            })
            .collect();
        let bounds = if b.is_empty() {
            json!(null)
        } else {
            json!([b.min.x / MM, b.min.y / MM, b.max.x / MM, b.max.y / MM])
        };
        json!({
            "stitches": d.stitch_count(),
            "blocks": blocks,
            "trims": trims,
            "thread_m": length / MM / 1000.0,
            "bounds": bounds,
            "sew_order": d.sew_order,
            "issues": issues,
        })
        .to_string()
    }

    /// The planned needle points in sewing order: x, y pairs in mm.
    pub fn stitch_points(&mut self) -> Vec<f32> {
        let d = self.design();
        let mut out = Vec::with_capacity(d.stitch_count() * 2);
        for bl in &d.blocks {
            for r in &bl.runs {
                out.extend(r.pts.iter().flat_map(|p| [(p.x / MM) as f32, (p.y / MM) as f32]));
            }
        }
        out
    }

    /// For each run of stitches: color block, first point, point count, cut before (1/0).
    pub fn stitch_runs(&mut self) -> Vec<u32> {
        let d = self.design();
        let mut out = Vec::new();
        let mut at = 0u32;
        for (bi, bl) in d.blocks.iter().enumerate() {
            for r in &bl.runs {
                out.extend([bi as u32, at, r.pts.len() as u32, r.trim_before as u32]);
                at += r.pts.len() as u32;
            }
        }
        out
    }

    /// Which object each needle point is for (as [`Studio::stitch_points`]
    /// lists them); `u32::MAX` where that isn't known.
    pub fn stitch_owners(&mut self) -> Vec<u32> {
        let d = self.design();
        let mut out = Vec::with_capacity(d.stitch_count());
        for (bi, bl) in d.blocks.iter().enumerate() {
            for (ri, r) in bl.runs.iter().enumerate() {
                let marks = d.stitch_shapes.get(bi).and_then(|b| b.get(ri));
                let mut k = 0usize;
                let mut owner = u32::MAX;
                for i in 0..r.pts.len() {
                    if let Some(m) = marks {
                        while k < m.len() && m[k].0 <= i {
                            owner = m[k].1 as u32;
                            k += 1;
                        }
                    }
                    out.push(owner);
                }
            }
        }
        out
    }

    /// Change objects' settings. `json` holds any of: `kind`, `color`,
    /// `angle`, `spacing`, `len`, `pull`, `underlay`, `repeats`, `width`,
    /// `trim`, `stop`, `hidden`, `locked`; a `null` puts a setting back to
    /// the fabric's own.
    pub fn set_params(&mut self, indices: Vec<u32>, json: &str) -> Result<(), JsError> {
        let v: Value = serde_json::from_str(json).map_err(err)?;
        let Some(map) = v.as_object() else {
            return Err(JsError::new("settings must be an object"));
        };
        let idx = self.idx(&indices);
        self.edit(|d| {
            for &i in &idx {
                let s = &mut d.shapes[i];
                let kind_now = default_kind(s);
                for (k, val) in map {
                    let num = val.as_f64();
                    let flag = val.as_bool();
                    let p: &mut Params = &mut s.params;
                    match k.as_str() {
                        "kind" => {
                            if let Some(kind) = val.as_str().and_then(Kind::parse) {
                                p.kind = Some(kind);
                            }
                        }
                        "color" => {
                            if let Some(c) = val.as_str().and_then(parse_hex) {
                                s.color = c;
                            }
                        }
                        "angle" => p.angle = num,
                        "spacing" => p.spacing = num.map(|n| n.clamp(0.1, 10.0)),
                        "len" => p.len = num.map(|n| n.clamp(0.5, 12.0)),
                        "pull" => p.pull = num.map(|n| n.clamp(0.0, 2.0)),
                        "underlay" => {
                            if kind_now == Kind::Satin {
                                p.underlay = flag;
                            } else {
                                p.fill_underlay = flag.map(|on| if on { 3 } else { 0 });
                                p.underlay = flag;
                            }
                        }
                        "repeats" => p.repeats = num.map(|n| n.clamp(1.0, 9.0) as u32),
                        "width" => p.width = num.map(|n| n.clamp(0.3, 20.0)),
                        "trim" => p.trim = flag.filter(|&b| b),
                        "stop" => p.stop = flag.filter(|&b| b),
                        "hidden" => p.hide = flag.filter(|&b| b),
                        "locked" => p.lock = flag.filter(|&b| b),
                        _ => {}
                    }
                }
            }
            d.sync()
        })
    }

    /// Move, scale or turn objects: an affine in mm (`[a b c d e f]`,
    /// x' = a·x + c·y + e).
    pub fn transform(&mut self, indices: Vec<u32>, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Result<(), JsError> {
        let idx = self.idx(&indices);
        let m = [a, b, c, d, e * MM, f * MM];
        self.edit(|doc| doc.transform(&idx, m))
    }

    pub fn delete(&mut self, indices: Vec<u32>) -> Result<(), JsError> {
        let idx = self.idx(&indices);
        self.edit(|d| d.delete_many(&idx))
    }

    /// Copy objects, moved by (`dx`, `dy`) mm. Returns the copies' indices.
    pub fn duplicate(&mut self, indices: Vec<u32>, dx: f64, dy: f64) -> Result<Vec<u32>, JsError> {
        let idx = self.idx(&indices);
        let added = self.edit(|d| d.duplicate(&idx, P::new(dx * MM, dy * MM)))?;
        Ok(added.into_iter().map(|i| i as u32).collect())
    }

    /// Edit Colors: the desktop's Recolor Artwork presets (zigzag::recolor)
    /// for the design as it is, each snapped to real threads of chart
    /// `chart` (an id from `thread_charts`). JSON: `{threads, schemes}`,
    /// `threads` the design's threads now (#rrggbb, in the order objects
    /// are listed), each scheme `{name, threads}` with what they'd become,
    /// in the same order. Schemes that change nothing are left out.
    pub fn color_schemes(&mut self, chart: &str) -> String {
        let threads = self.threads_in_design();
        let now: Vec<String> = threads.iter().map(|t| hex(t.rgb)).collect();
        let chart: Vec<([u8; 3], [f64; 3])> = chart_threads(chart)
            .into_iter()
            .map(|(_, _, c)| (c, zigzag::formats::rgb_to_lab(c)))
            .collect();
        let mut schemes = Vec::new();
        if !threads.is_empty() && !chart.is_empty() {
            let nearest = |c: [u8; 3]| -> Vec<[u8; 3]> {
                let lab = zigzag::formats::rgb_to_lab(c);
                let mut all: Vec<([u8; 3], f64)> =
                    chart.iter().map(|&(rgb, l)| (rgb, zigzag::formats::delta_e2000(lab, l))).collect();
                all.sort_by(|a, b| a.1.total_cmp(&b.1));
                all.into_iter().take(5).map(|(rgb, _)| rgb).collect()
            };
            for p in recolor::presets(&threads) {
                let mut rows = recolor::rows(&threads, recolor::Preserve::default());
                let (method, adjust) = recolor::fill(&threads, &mut rows, p);
                let new = recolor::assign(&threads, &rows, method, adjust);
                let to = recolor::snap(&threads, &new, &nearest);
                if to.iter().zip(&threads).any(|(a, t)| *a != t.rgb) {
                    let name = match p {
                        recolor::Preset::Hue(h) => recolor::hue_name(h),
                        recolor::Preset::Pastel => "Pastel",
                        recolor::Preset::Vivid => "Vivid",
                        recolor::Preset::Soft => "Soft",
                        recolor::Preset::Autumn => "Autumn",
                    };
                    schemes.push(json!({"name": name, "threads": to.iter().map(|&c| hex(c)).collect::<Vec<_>>()}));
                }
            }
        }
        json!({"threads": now, "schemes": schemes}).to_string()
    }

    /// Sew in other threads: each object in thread `from[i]` is made
    /// `to[i]` (JSON arrays of #rrggbb, as `color_schemes` gives them), all
    /// at once, as one undo step.
    pub fn recolor(&mut self, from: &str, to: &str) -> Result<(), JsError> {
        let list = |v: &str| -> Result<Vec<[u8; 3]>, JsError> {
            let v: Vec<String> = serde_json::from_str(v).map_err(err)?;
            v.iter().map(|c| parse_hex(c).ok_or_else(|| JsError::new(&format!("not a color: {c}")))).collect()
        };
        let swaps: Vec<([u8; 3], [u8; 3])> = list(from)?.into_iter().zip(list(to)?).filter(|(a, b)| a != b).collect();
        if swaps.is_empty() {
            return Ok(());
        }
        self.edit(|d| {
            for s in &mut d.shapes {
                if let Some(&(_, c)) = swaps.iter().find(|(f, _)| *f == s.color) {
                    s.color = c;
                }
            }
            d.sync()
        })
    }

    /// The design's threads, once each, in the order objects are listed,
    /// with the stitches each sews (what's off or hidden isn't sewn).
    fn threads_in_design(&mut self) -> Vec<recolor::Thread> {
        let per_shape = self.design().per_shape.clone();
        let mut out: Vec<recolor::Thread> = Vec::new();
        for (i, s) in self.doc.shapes.iter().enumerate() {
            if s.params.kind == Some(Kind::Skip) || s.params.hidden() {
                continue;
            }
            let n = per_shape.get(i).copied().unwrap_or(0);
            match out.iter_mut().find(|t| t.rgb == s.color) {
                Some(t) => t.stitches += n,
                None => out.push(recolor::Thread { rgb: s.color, stitches: n }),
            }
        }
        out
    }

    /// The document's settings, as JSON.
    pub fn settings(&self) -> String {
        let s = &self.doc.settings;
        json!({
            "name": self.doc.name,
            "fabric": s.fabric,
            "hoop": [s.hoop.0, s.hoop.1],
            "cloth": hex(s.cloth),
            "remove_overlaps": s.remove_overlaps,
            "group_colors": s.group_colors,
        })
        .to_string()
    }

    /// Change the document's settings: any of `name`, `fabric`, `hoop`
    /// (`[w, h]` mm), `cloth`, `remove_overlaps`, `group_colors`.
    pub fn set_settings(&mut self, json: &str) -> Result<(), JsError> {
        let v: Value = serde_json::from_str(json).map_err(err)?;
        self.edit(|d| {
            if let Some(n) = v.get("name").and_then(Value::as_str) {
                d.name = n.to_string();
            }
            if let Some(f) = v.get("fabric").and_then(Value::as_str)
                && Fabric::by_id(f).is_some()
            {
                d.settings.fabric = f.to_string();
            }
            if let Some(h) = v.get("hoop").and_then(Value::as_array)
                && let (Some(w), Some(hh)) = (h.first().and_then(Value::as_f64), h.get(1).and_then(Value::as_f64))
            {
                d.settings.hoop = (w.clamp(20.0, 500.0), hh.clamp(20.0, 500.0));
            }
            if let Some(c) = v.get("cloth").and_then(Value::as_str).and_then(parse_hex) {
                d.settings.cloth = c;
            }
            if let Some(b) = v.get("remove_overlaps").and_then(Value::as_bool) {
                d.settings.remove_overlaps = b;
            }
            if let Some(b) = v.get("group_colors").and_then(Value::as_bool) {
                d.settings.group_colors = b;
            }
            d.sync()
        })
    }

    /// The design as a machine file: `pes`, `dst`, `exp`, `jef`, `vp3` or `pec`.
    pub fn export(&mut self, ext: &str) -> Result<Vec<u8>, JsError> {
        let opt = self.doc.settings.export_options();
        let d = self.design();
        if d.stitch_count() == 0 {
            return Err(JsError::new("There are no stitches to export yet"));
        }
        zigzag::formats::write_format_with(d, ext, &opt).map_err(err)
    }

    /// The stitches as a plan file (`formats::plan`), the form the server
    /// keeps beside a saved design: share pages play it and write machine
    /// files from it.
    pub fn plan_file(&mut self) -> Result<Vec<u8>, JsError> {
        let opt = self.doc.settings.export_options();
        let d = self.design();
        if d.stitch_count() == 0 {
            return Err(JsError::new("There are no stitches yet"));
        }
        Ok(zigzag::formats::plan::write(d, &opt))
    }

    /// The document as an SVG, its stitch settings saved in it.
    pub fn to_svg(&mut self) -> Result<String, JsError> {
        self.doc.sync().map_err(err)?;
        self.doc.to_svg().map_err(err)
    }

    pub fn undo(&mut self) -> bool {
        let Some(d) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.doc, d));
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(d) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.doc, d));
        self.changed();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
