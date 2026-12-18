//! Raster logos (PNG, JPEG, WebP, GIF, BMP, TIFF) traced into SVG artwork for
//! stitching, with VectorCraft's Image Trace (vendor/vectorcraft-trace).
//!
//! Embroidery wants a few flat colours, clean closed regions without specks,
//! smooth outlines, and thin lines as single lines (run or satin stitches),
//! so the options here are said in those terms and mapped onto the tracer's:
//! flat art goes through its Flat Logo mode (edges placed to a fraction of a
//! pixel, corners restored, lines and circles exact); anything else, or a
//! request for centre lines, through its Color mode.

use anyhow::{Result, anyhow};
use crate::geom::{FillRule, P};
use vectorcraft_trace::{Method, Mode, Palette, Raster, TraceError, TraceParams, TraceResult};

mod image;
mod sketch;
mod mask;
pub use sketch::{LineFinder, LineMethod, SketchCache, sketch};
pub use mask::{MaskOptions, clean_mask};
pub use image::{ImageEdits, LineDrawing, trace_lines};

/// File extensions that open as traced images.
pub const IMAGE_FORMATS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tiff"];

/// Whether `ext` (no dot, any case) is an image this module traces.
pub fn is_image(ext: &str) -> bool {
    let e = ext.to_ascii_lowercase();
    IMAGE_FORMATS.contains(&e.as_str()) || e == "tif"
}

/// How to trace an image for embroidery.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "gui-gl", derive(serde::Serialize, serde::Deserialize))]
pub struct TraceOptions {
    /// How many thread colours, 2–10; 0 finds them.
    pub colors: u32,
    /// Leave out the white background (and other white areas).
    pub remove_background: bool,
    /// Trace lines no wider than `line_width_mm` as single lines (run or
    /// satin stitches) instead of thin filled shapes.
    pub lines: bool,
    pub line_width_mm: f64,
    /// 0–100: how closely outlines follow the pixels. Lower values also
    /// smooth fine texture in posterized fills before fitting the curves.
    pub detail: f64,
    /// Areas smaller than this across (mm) are dropped as specks.
    pub speckle_mm: f64,
    /// Width of the traced artwork (mm).
    pub width_mm: f64,
    /// Thread colours to use: each traced colour becomes the nearest of these.
    /// Empty keeps the image's own colours.
    pub threads: Vec<[u8; 3]>,
    /// Threads already in use (a design's own): a traced colour within
    /// `palette_reach` of one becomes it, before `threads` are looked at.
    pub palette: Vec<[u8; 3]>,
    /// How far (CIEDE2000) a colour may be from a palette thread and still
    /// become it.
    pub palette_reach: f64,
    /// Each colour whole, extending under the colours over it (a disc
    /// with a bar across it is a whole disc and the bar), as a hand
    /// draws it; not pieces that meet edge to edge.
    pub stacked: bool,
    /// Put the shapes in the order a digitizer sews them, each thread's
    /// pieces one object (see `arrange`): fewer thread changes and trims.
    /// Off: every piece its own object, in the tracer's order, as
    /// faithful as can be.
    pub sewing_order: bool,
}

impl Default for TraceOptions {
    fn default() -> Self {
        TraceOptions {
            colors: 0,
            remove_background: true,
            lines: false,
            line_width_mm: 1.5,
            detail: 60.0,
            speckle_mm: 0.5,
            width_mm: 80.0,
            threads: Vec::new(),
            palette: Vec::new(),
            palette_reach: 10.0,
            stacked: false,
            sewing_order: true,
        }
    }
}

/// A decoded image, ready to trace (decode once, trace many times).
#[derive(Clone)]
pub struct Image {
    raster: Raster,
}

impl Image {
    pub fn decode(bytes: &[u8]) -> Result<Image> {
        let raster = Raster::decode_to_fit(bytes).map_err(|e| anyhow!("{e}"))?;
        Ok(Image { raster })
    }
    pub fn size(&self) -> (u32, u32) {
        (self.raster.width, self.raster.height)
    }
    /// The image as RGBA bytes (for showing it).
    pub fn rgba(&self) -> &[u8] {
        &self.raster.rgba
    }
    /// Whether the tracer would treat white as the background.
    pub fn has_white_background(&self) -> bool {
        white_background(&self.raster)
    }
    /// How wide it's made when nobody says, mm: as big as fits 80% of the
    /// hoop both ways, to the half millimeter.
    pub fn width_for(&self, hoop_mm: (f64, f64)) -> f64 {
        let (w, h) = self.size();
        let aspect = h as f64 / w.max(1) as f64;
        let width = (hoop_mm.0 * 0.8).min(hoop_mm.1 * 0.8 / aspect).max(5.0);
        (width * 2.0).round() / 2.0
    }
}

/// A picture on white cut down to its subject, with a margin of a
/// twentieth of its size, as PNG bytes: a generated picture tends to leave
/// much of its square empty, and a lesson imports it at a set size, so the
/// subject is drawn large. A picture with nothing but white comes back
/// whole.
pub fn crop_to_subject(bytes: &[u8]) -> Result<(Vec<u8>, (u32, u32))> {
    let img = Raster::decode(bytes).map_err(|e| anyhow!("{e}"))?;
    let (w, h) = (img.width, img.height);
    // (Nearly white, or see-through: ground. JPEG leaves faint specks in
    // white, so a pixel counts only well off it.)
    let ink = |x: u32, y: u32| {
        let p = img.pixel(x, y);
        p[3] > 32 && p[..3].iter().any(|&c| c < 225)
    };
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if ink(x, y) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 || y0 > y1 {
        return Ok((img.encode_png(), (w, h)));
    }
    let m = ((x1 - x0).max(y1 - y0) / 20).max(2);
    let (x0, y0) = (x0.saturating_sub(m), y0.saturating_sub(m));
    let (x1, y1) = ((x1 + m).min(w - 1), (y1 + m).min(h - 1));
    let out = Raster::from_fn(x1 - x0 + 1, y1 - y0 + 1, |x, y| img.pixel(x0 + x, y0 + y));
    Ok((out.encode_png(), (out.width, out.height)))
}

/// A trace, as SVG text in millimetres.
#[derive(Clone, Debug)]
pub struct Traced {
    pub svg: String,
    /// The thread colours used, most area first.
    pub colors: Vec<[u8; 3]>,
    pub shapes: usize,
    pub lines: usize,
    /// How it was traced, for the person: "flat logo" or "posterized".
    pub method: &'static str,
}

/// The most anchor points a trace may have before it is refused (a photo
/// traced in detail makes far more stitch-objects than anyone could sew).
const MAX_ANCHORS: usize = 60_000;

/// The most threads Auto colours gives a picture that isn't flat art: a
/// photo's or a gradient's shades, posterized to as many as a home
/// machine's design sensibly takes.
const AUTO_THREADS: u32 = 8;

/// The most colours (white aside) that Flat Logo traces a picture in: a
/// logo's handful. A picture it finds more in is shaded art, posterized.
const FLAT_MOST: usize = 6;

// The background is white when most of the picture's edge is (of
// its pixels that aren't see-through): then white is left out
// everywhere (the cloth shows through, inside letters too). On a
// picture with a background of another colour (or none), white areas
// (eyes, highlights, white lettering) are sewn in white.
fn white_background(r: &Raster) -> bool {
    let (rw, rh) = (r.width, r.height);
    let edge = (0..rw)
        .flat_map(|x| [(x, 0), (x, rh.saturating_sub(1))])
        .chain((0..rh).flat_map(|y| [(0, y), (rw.saturating_sub(1), y)]));
    let (mut white, mut seen) = (0usize, 0usize);
    for (x, y) in edge {
        let px = r.pixel(x, y);
        if px[3] >= 128 {
            seen += 1;
            white += usize::from(is_white([px[0], px[1], px[2]]));
        }
    }
    seen > 0 && white * 2 >= seen
}

/// White as the tracer's own Ignore White has it: every channel 245 or
/// more (a light grey, a face's, say, isn't).
fn is_white(c: [u8; 3]) -> bool {
    c.iter().all(|&v| v >= 245)
}

/// Within 30 levels of white (as the tracer's own Ignore White).
fn near_white(c: [u8; 3]) -> bool {
    c.iter().map(|&v| (255.0 - f64::from(v)).powi(2)).sum::<f64>() <= 900.0
}

/// Trace an image file's bytes.
pub fn trace_bytes(bytes: &[u8], o: &TraceOptions) -> Result<Traced> {
    trace(&Image::decode(bytes)?, o)
}

/// Trace `img` with `o`.
pub fn trace(img: &Image, o: &TraceOptions) -> Result<Traced> {
    let r = &img.raster;
    let width_mm = if o.width_mm.is_finite() && o.width_mm > 1.0 {
        o.width_mm
    } else {
        80.0
    };
    // Millimetres per pixel.
    let mm = width_mm / f64::from(r.width.max(1));
    let px = |v_mm: f64| (v_mm / mm).max(0.0);
    let detail = if o.detail.is_finite() {
        o.detail.clamp(0.0, 100.0)
    } else {
        60.0
    };
    let speck_area = px(o.speckle_mm.max(0.0)).powi(2);
    let colors = if (2..=10).contains(&o.colors) {
        Some(o.colors)
    } else {
        None
    };

    // At 0%, smooth features around half a millimetre wide. Allow a few
    // pixels on coarse sources, but never more than 2% of the short side.
    // Ease off toward 100% and leave thin strokes intact when requested.
    let region_width = if o.lines {
        0.0
    } else {
        let limit = f64::from(r.width.min(r.height)) / 50.0;
        px(0.55).max(3.0).min(limit) * (1.0 - detail / 100.0).powf(1.6)
    };
    let color_params = |method_colors: Option<u32>| TraceParams {
        mode: Mode::Color,
        palette: if method_colors.is_some() {
            Palette::Limited
        } else {
            Palette::Automatic
        },
        colors: method_colors.unwrap_or(6),
        color_detail: 85.0,
        paths: detail,
        region_width,
        corners: 60.0,
        noise: speck_area.round().clamp(0.0, 1e6) as u32,
        // (White is traced as a colour and left out after, only where it's
        // the background: see `to_svg`. The engine's own Ignore White
        // leaves out every white area, eyes and highlights too, and cuts
        // holes that leave gaps along the edges.)
        ignore_white: false,
        snap_curves_to_lines: true,
        fills: true,
        strokes: o.lines,
        stroke_width: px(o.line_width_mm).max(1.0),
        method: if o.stacked { Method::Overlapping } else { Method::Abutting },
        ..TraceParams::default()
    };
    let logo_params = TraceParams {
        mode: Mode::Logo,
        colors: colors.unwrap_or(8),
        paths: detail,
        corners: 50.0,
        // Logo mode drops areas under noise/10 px².
        noise: (speck_area * 10.0).round().clamp(0.0, 1e7) as u32,
        ignore_white: false,
        snap_curves_to_lines: true,
        method: if o.stacked { Method::Overlapping } else { Method::Abutting },
        ..TraceParams::default()
    };

    // Flat Logo first (it has no centre lines); anything that isn't flat art
    // is posterized instead.
    // Posterized, with colours found (Auto): the image's own, when they're
    // few enough to sew; a photo's or a gradient's, AUTO_THREADS of them
    // (and the white left out, when it is).
    let posterized = || -> Result<TraceResult> {
        if colors.is_some() {
            return run(r, &color_params(colors));
        }
        let others = |t: &TraceResult| t.palette.iter().filter(|c| !(o.remove_background && near_white(**c))).count();
        // (One more, when white's left out and is one of them.)
        let capped = || {
            let t = run(r, &color_params(Some(AUTO_THREADS + u32::from(o.remove_background))))?;
            if others(&t) > AUTO_THREADS as usize {
                run(r, &color_params(Some(AUTO_THREADS)))
            } else {
                Ok(t)
            }
        };
        match vectorcraft_trace::trace_within(r, &color_params(None), MAX_ANCHORS) {
            Ok(t) => {
                if others(&t) > AUTO_THREADS as usize { capped() } else { Ok(t) }
            }
            Err(TraceError::TooComplex { .. }) => capped(),
            Err(e) => Err(explain(e)),
        }
    };
    let (result, method) = if o.lines {
        (posterized()?, "posterized")
    } else {
        match vectorcraft_trace::trace_within(r, &logo_params, MAX_ANCHORS) {
            // Flat Logo needs at least one non-white palette entry.
            // Preserve white-only artwork when keeping the background,
            // including on a retry after removal produced no shapes.
            Ok(t) if !o.remove_background && t.paths.is_empty() && t.palette.is_empty()
                && r.rgba.chunks_exact(4).any(|p| p[3] >= 128 && is_white([p[0], p[1], p[2]])) =>
            {
                (posterized()?, "posterized")
            }
            // (More colours than a logo has, besides white: shaded art,
            // whose shades Flat Logo takes for the blend along an edge
            // and splits between the colours either side, raggedly.)
            Ok(t) if t.palette.iter().filter(|c| !near_white(**c)).count() > FLAT_MOST => {
                (posterized()?, "posterized")
            }
            Ok(t) => (t, "flat logo"),
            Err(TraceError::NotFlat { .. }) => (posterized()?, "posterized"),
            Err(e) => return Err(explain(e)),
        }
    };
    Ok(to_svg(
        &result,
        r,
        mm,
        &o.threads,
        (&o.palette, o.palette_reach),
        o.remove_background,
        o.stacked,
        // Flat Logo lays its shapes one over another, the biggest first
        // (white a colour of its own).
        method == "flat logo",
        o.sewing_order,
        o.speckle_mm.max(0.0),
        method,
        None,
    ))
}

fn run(r: &Raster, p: &TraceParams) -> Result<TraceResult> {
    vectorcraft_trace::trace_within(r, p, MAX_ANCHORS).map_err(explain)
}

fn explain(e: TraceError) -> anyhow::Error {
    match e {
        TraceError::TooComplex { .. } => anyhow!(
            "this image has too much detail to stitch. Try fewer colours, less detail or a bigger speck size, or start from a simpler logo"
        ),
        e => anyhow!("{e}"),
    }
}

fn nearest_with_dist(c: [u8; 3], threads: &[[u8; 3]]) -> ([u8; 3], f64) {
    let mut best: Option<([u8; 3], f64)> = None;
    for &t in threads {
        let d = crate::formats::perceptual_distance(c, t);
        if best.is_none_or(|(_, bd)| d.total_cmp(&bd) == std::cmp::Ordering::Less) {
            best = Some((t, d));
        }
    }
    best.unwrap_or((c, 0.0))
}

/// Write SVG path data for a kurbo path directly into `d`, numbers to 3 decimal places.
fn write_svg_d(d: &mut String, path: &kurbo::BezPath) {
    use crate::bezier::write_num;
    use kurbo::PathEl;
    let pt = |d: &mut String, p: kurbo::Point| {
        write_num(d, p.x);
        d.push(' ');
        write_num(d, p.y);
    };
    let mut first = true;
    for el in path.elements() {
        if !first {
            d.push(' ');
        }
        first = false;
        match *el {
            PathEl::MoveTo(p) => {
                d.push('M');
                pt(d, p);
            }
            PathEl::LineTo(p) => {
                d.push('L');
                pt(d, p);
            }
            PathEl::QuadTo(a, p) => {
                d.push('Q');
                pt(d, a);
                d.push(' ');
                pt(d, p);
            }
            PathEl::CurveTo(a, b, p) => {
                d.push('C');
                pt(d, a);
                d.push(' ');
                pt(d, b);
                d.push(' ');
                pt(d, p);
            }
            PathEl::ClosePath => d.push('Z'),
        }
    }
}

/// A traced shape on its way to the SVG.
struct Piece {
    /// Where the tracer listed it (its painter's order).
    k: usize,
    color: [u8; 3],
    /// Its colour as traced (`color` is the thread it became).
    traced: [u8; 3],
    pixels: usize,
    /// In pixels, as traced.
    path: kurbo::BezPath,
    /// Stroke width (pixels) and square caps, for a line.
    stroke: Option<(f64, bool)>,
    /// A fill's outline, in design units (0.1 mm); empty for a line.
    rings: Vec<crate::geom::Polyline>,
    /// Box, design units.
    bounds: crate::geom::Bounds,
    /// Net area, mm².
    area: f64,
    /// Width across (mm), as a band: twice the area over the outline's
    /// length. A disc's is its radius, a ring's its width.
    width: f64,
    /// How many separate pieces it has, and holes in them.
    parts: usize,
    holes: usize,
    role: Role,
    satin: bool,
    angle: Option<i32>,
}

/// What a traced shape is to a digitizer, which says when it's sewn: the
/// areas first, then what's drawn on them (lines, and narrow bands, which
/// are outlines), then the border round the whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Role {
    Area,
    Line,
    Border,
}

/// Bands no wider than this (mm) are lines drawn in the picture: outlines,
/// and borders (a patch's is 3 to 5 mm), which satin suits.
const BAND_MM: f64 = 5.0;

/// A fill shape's measures from its rings (design units).
fn measure(rings: &[crate::geom::Polyline]) -> (f64, f64, usize, usize) {
    let (mut area, mut length) = (0.0, 0.0);
    let mut holes = 0;
    let parts = crate::boolean::parts(rings, FillRule::EvenOdd);
    let count = parts.len();
    for part in parts {
        for (n, ring) in part.iter().enumerate() {
            let a = crate::boolean::ring_area(ring).abs();
            if n == 0 {
                area += a;
            } else {
                area -= a;
                holes += 1;
            }
            length += ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.dist(*b)).sum::<f64>();
        }
    }
    let area = area.max(0.0) / 100.0;
    let width = if length > 0.0 { 2.0 * area / (length / 10.0) } else { 0.0 };
    (area, width, count, holes)
}

/// A kurbo path in pixels as rings in design units.
fn rings_of(path: &kurbo::BezPath, units: f64) -> Vec<crate::geom::Polyline> {
    let mut rings: Vec<crate::geom::Polyline> = Vec::new();
    let mut cur: crate::geom::Polyline = Vec::new();
    kurbo::flatten(path.iter(), 0.25, |el| match el {
        kurbo::PathEl::MoveTo(p) => {
            if cur.len() >= 3 {
                rings.push(std::mem::take(&mut cur));
            }
            cur.clear();
            cur.push(P::new(p.x * units, p.y * units));
        }
        kurbo::PathEl::LineTo(p) => cur.push(P::new(p.x * units, p.y * units)),
        kurbo::PathEl::ClosePath => {
            if cur.len() >= 3 {
                rings.push(std::mem::take(&mut cur));
            }
            cur.clear();
        }
        _ => {}
    });
    if cur.len() >= 3 {
        rings.push(cur);
    }
    rings
}

/// Whether a band sews cleanly as a satin: its columns found, none too
/// narrow or wide to sew, and not chopped into more than its length asks.
fn satin_sews(rings: &[crate::geom::Polyline], width: f64, length_mm: f64) -> bool {
    use crate::svg::{Part, Shape};
    let simple = crate::boolean::simplify_rings(rings, 0.5);
    if simple.is_empty() || simple.iter().map(Vec::len).sum::<usize>() > 300 {
        return false;
    }
    let shape = Shape {
        id: String::new(),
        part: Part::Fill,
        label: String::new(),
        color: [0, 0, 0],
        paint: [0, 0, 0],
        geometry: crate::svg::Geometry::Fill {
            rings: simple,
            rule: FillRule::EvenOdd,
        },
        params: crate::params::Params {
            kind: Some(crate::params::Kind::Satin),
            ..Default::default()
        },
        uid: 0,
        groups: Vec::new(),
        outline: false,
        origin: P::default(),
        joined: Vec::new(),
        stitches: None,
        photo: None,
        satin_guides: None,
    };
    let rails = crate::design::satin_rails(&shape);
    let most = ((length_mm / (width * 4.0)).ceil() as usize).clamp(4, 12);
    if rails.is_empty() || rails.len() > most {
        return false;
    }
    rails.into_iter().all(|r| {
        let Ok(r) = r else { return false };
        let pairs = crate::stitch::satin::pairs(&r, 10.0);
        !pairs.is_empty() && {
            let mean = pairs.iter().map(|(a, b)| a.dist(*b)).sum::<f64>() / pairs.len() as f64;
            (10.0..=65.0).contains(&mean)
        }
    })
}

/// Of the fill angles that differ from the touching fills' by 30° or more
/// (so neighbours don't pull the cloth one way), the one that cuts the
/// shape into the fewest sections: each section after the first is a jump
/// or a trim.
fn fill_angle(rings: &[crate::geom::Polyline], near: &[i32]) -> i32 {
    const ANGLES: [i32; 6] = [0, 45, -45, 90, 25, -25];
    let apart = |a: i32, b: i32| {
        let d = (a - b).rem_euclid(180);
        d.min(180 - d)
    };
    let ok: Vec<i32> = ANGLES
        .iter()
        .copied()
        .filter(|&a| near.iter().all(|&b| apart(a, b) >= 30))
        .collect();
    let pool = if ok.is_empty() { ANGLES.to_vec() } else { ok };
    if pool.len() == 1 || rings.iter().map(Vec::len).sum::<usize>() > 1500 {
        return pool[0];
    }
    let rows = |deg: i32| {
        let p = crate::stitch::fill::FillParams {
            angle: f64::from(deg).to_radians(),
            spacing: 8.0,
            len: 30.0,
            inset: 0.0,
            pull: 0.0,
            texture: Default::default(),
            bottom_up: false,
            min_stitch: 1.0,
            origin: P::default(),
            pattern: None,
            pattern_only: None,
            fade: 0.0,
        };
        crate::stitch::fill::tatami(rings, FillRule::EvenOdd, &p).len()
    };
    pool.iter().copied().min_by_key(|&a| rows(a)).unwrap_or(0)
}

/// Put traced pieces in the order a digitizer sews them, and join each
/// thread's run of them into one object: areas, then lines and outlines,
/// then the border round it all; in each, a thread at a time (the biggest
/// first, and one that goes on into the next stage last, so it carries
/// on without a change); a thread's pieces in the tracer's order (the
/// planner finds the short way round them). Narrow bands that sew cleanly
/// as satin become satin. Pieces stacked one over another (`stacked`
/// tracing) keep the tracer's order where they overlap.
fn arrange(mut pieces: Vec<Piece>, stacked: bool) -> Vec<Piece> {
    let n = pieces.len();
    // Roles.
    let total: f64 = pieces.iter().map(|p| p.area).sum();
    for i in 0..n {
        if pieces[i].stroke.is_some() {
            pieces[i].role = Role::Line;
            continue;
        }
        let p = &pieces[i];
        let length = (p.bounds.width().max(p.bounds.height())) / 10.0;
        // Thin everywhere, not just on average: drawn in by a little more
        // than half its width, next to nothing of it is left.
        let band = p.width <= BAND_MM
            && length >= 4.0 * p.width
            && p.rings.iter().map(Vec::len).sum::<usize>() <= 2000
            && {
                let simple = crate::boolean::simplify_rings(&p.rings, 0.5);
                let core = crate::boolean::offset(&simple, FillRule::EvenOdd, -6.0 * p.width);
                measure(&core).0 < 0.06 * p.area
            };
        if !band {
            continue;
        }
        // A band round most of the rest is the border.
        let inside: f64 = pieces
            .iter()
            .enumerate()
            .filter(|&(j, q)| {
                j != i && {
                    let c = q.bounds.center();
                    p.bounds.min.x <= c.x && c.x <= p.bounds.max.x && p.bounds.min.y <= c.y && c.y <= p.bounds.max.y
                }
            })
            .map(|(_, q)| q.area)
            .sum();
        let role = if inside >= 0.75 * (total - p.area) && total > p.area {
            Role::Border
        } else {
            Role::Line
        };
        // One piece, a ring at most twice holed (what columns can follow),
        // and a millimetre wide or more (narrower columns don't sew).
        let satin = p.parts == 1
            && p.holes <= 2
            && p.width >= 1.0
            && satin_sews(&p.rings, p.width, length * 2.0);
        pieces[i].role = role;
        pieces[i].satin = satin;
    }
    // What must stay before what: in stacked tracing, overlapping pieces.
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg: Vec<usize> = vec![0; n];
    if stacked {
        for j in 0..n {
            let b = &pieces[j].bounds;
            for i in 0..j {
                let a = &pieces[i].bounds;
                if a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y {
                    dependents[i].push(j);
                    indeg[j] += 1;
                }
            }
        }
    }
    // Order: the lowest stage with anything free; in it, stay in the thread
    // in the needle while it has a piece free; else the thread with the most
    // area free in this stage, putting off one that's also in a later stage.
    let mut ready: std::collections::BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut remaining_by_role: std::collections::HashMap<(Role, [u8; 3]), usize> =
        std::collections::HashMap::new();
    for p in &pieces {
        *remaining_by_role.entry((p.role, p.color)).or_default() += 1;
    }
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut thread: Option<[u8; 3]> = None;
    while order.len() < n {
        let stage = ready.iter().map(|&i| pieces[i].role).min().expect("deps point back");
        let here: Vec<usize> = ready.iter().copied().filter(|&i| pieces[i].role == stage).collect();
        let pick = here
            .iter()
            .copied()
            .find(|&i| Some(pieces[i].color) == thread)
            .unwrap_or_else(|| {
                let mut area_of: std::collections::HashMap<[u8; 3], f64> =
                    std::collections::HashMap::new();
                for &i in &here {
                    *area_of.entry(pieces[i].color).or_default() += pieces[i].area;
                }
                let later = |c: [u8; 3]| {
                    remaining_by_role
                        .iter()
                        .any(|(&(r, col), &cnt)| cnt > 0 && r > stage && col == c)
                };
                *here
                    .iter()
                    .min_by(|&&a, &&b| {
                        let (ca, cb) = (pieces[a].color, pieces[b].color);
                        later(ca)
                            .cmp(&later(cb))
                            .then(area_of[&cb].total_cmp(&area_of[&ca]))
                            .then(a.cmp(&b))
                    })
                    .expect("something free")
            });
        ready.remove(&pick);
        if let Some(cnt) = remaining_by_role.get_mut(&(pieces[pick].role, pieces[pick].color)) {
            *cnt -= 1;
        }
        for &dep in &dependents[pick] {
            indeg[dep] -= 1;
            if indeg[dep] == 0 {
                ready.insert(dep);
            }
        }
        thread = Some(pieces[pick].color);
        order.push(pick);
    }
    let mut slots: Vec<Option<Piece>> = pieces.into_iter().map(Some).collect();
    let ordered: Vec<Piece> = order.into_iter().filter_map(|i| slots[i].take()).collect();
    // Join runs: same thread, role and stitch; a border stays its own.
    let mut out: Vec<Piece> = Vec::with_capacity(ordered.len());
    for p in ordered {
        if let Some(last) = out.last_mut()
            && last.color == p.color
            && last.role == p.role
            && p.role != Role::Border
            && last.satin == p.satin
            && last.stroke.is_none()
            && p.stroke.is_none()
            && !stacked
        {
            last.path.extend(p.path.elements().iter().copied());
            last.rings.extend(p.rings);
            last.pixels += p.pixels;
            last.area += p.area;
            last.bounds.add(p.bounds.min);
            last.bounds.add(p.bounds.max);
            continue;
        }
        out.push(p);
    }
    // Fill angles, apart from the touching fills sewn before.
    let mut placed: Vec<(crate::geom::Bounds, i32)> = Vec::new();
    for p in out.iter_mut() {
        if p.stroke.is_some() || p.satin {
            continue;
        }
        let b = p.bounds;
        let near: Vec<i32> = placed
            .iter()
            .filter(|(q, _)| q.min.x <= b.max.x + 10.0 && b.min.x <= q.max.x + 10.0 && q.min.y <= b.max.y + 10.0 && b.min.y <= q.max.y + 10.0)
            .map(|&(_, a)| a)
            .collect();
        let a = fill_angle(&p.rings, &near);
        p.angle = (a != 0).then_some(a);
        placed.push((b, a));
    }
    out
}

/// The pieces either side of `rings`' outline, a little past `width_mm`
/// across, and how often each was found there; where pieces are stacked,
/// the one on top. Pieces `skip` says are passed over.
fn neighbours(
    pieces: &[Piece],
    rings: &[crate::geom::Polyline],
    width_mm: f64,
    skip: impl Fn(usize) -> bool,
) -> Vec<(usize, usize)> {
    let reach = width_mm * 10.0 + 3.0;
    let mut seen: Vec<(usize, usize)> = Vec::new();
    for ring in rings {
        let n = ring.len();
        let step = (n / 24).max(1);
        for k in (0..n).step_by(step) {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = dx.hypot(dy);
            if len <= 0.0 {
                continue;
            }
            let normal = P::new(-dy / len * reach, dx / len * reach);
            let mid = P::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            for q in [P::new(mid.x + normal.x, mid.y + normal.y), P::new(mid.x - normal.x, mid.y - normal.y)] {
                if crate::geom::point_inside(rings, FillRule::EvenOdd, q) {
                    continue;
                }
                let hit = pieces.iter().enumerate().rev().find(|&(j, o)| {
                    !skip(j)
                        && o.stroke.is_none()
                        && o.bounds.min.x <= q.x
                        && q.x <= o.bounds.max.x
                        && o.bounds.min.y <= q.y
                        && q.y <= o.bounds.max.y
                        && crate::geom::point_inside(&o.rings, FillRule::EvenOdd, q)
                });
                if let Some((j, _)) = hit {
                    match seen.iter_mut().find(|(s, _)| *s == j) {
                        Some(s) => s.1 += 1,
                        None => seen.push((j, 1)),
                    }
                }
            }
        }
    }
    seen
}

/// `p` given the outline `rings` (design units): its path and measures.
fn reshape(p: &mut Piece, rings: Vec<crate::geom::Polyline>, units: f64) {
    let (area, width, parts, holes) = measure(&rings);
    let mut bounds = crate::geom::Bounds::empty();
    for q in rings.iter().flatten() {
        bounds.add(*q);
    }
    p.path = path_of(&rings, units);
    p.rings = rings;
    (p.area, p.width, p.parts, p.holes, p.bounds) = (area, width, parts, holes, bounds);
}

/// Each of `into`'s pieces (index into `pieces`, rings to join it) made
/// one with those rings: no island of its own to sew (and trim to).
fn merge_into(pieces: &mut [Piece], into: Vec<(usize, Vec<crate::geom::Polyline>)>, units: f64) {
    let mut by: std::collections::BTreeMap<usize, Vec<(Vec<crate::geom::Polyline>, FillRule)>> = Default::default();
    for (j, rings) in into {
        by.entry(j).or_default().push((rings, FillRule::EvenOdd));
    }
    for (j, mut more) in by {
        more.push((std::mem::take(&mut pieces[j].rings), FillRule::EvenOdd));
        let joined = crate::boolean::union(&more);
        reshape(&mut pieces[j], joined, units);
    }
}

/// Rings in design units as a path in pixels.
fn path_of(rings: &[crate::geom::Polyline], units: f64) -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    for ring in rings {
        for (n, q) in ring.iter().enumerate() {
            let pt = kurbo::Point::new(q.x / units, q.y / units);
            if n == 0 { path.move_to(pt) } else { path.line_to(pt) }
        }
        path.close_path();
    }
    path
}

/// Shapes laid one over another (each listed over those before it), cut
/// apart: each without what's over it, so they meet edge to edge, as a
/// digitizer's pieces do, and a hole is a hole (white in a letter, left
/// out, shows the cloth, not the colour under it). Exact, so there are no
/// gaps where they meet. A shape covered whole goes.
fn cut_apart(pieces: &mut Vec<Piece>, units: f64) {
    let n = pieces.len();
    let over = |a: &crate::geom::Bounds, b: &crate::geom::Bounds| {
        a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
    };
    // (Each shape's own outline, cleaned once.)
    let clean: Vec<Vec<crate::geom::Polyline>> = pieces
        .iter()
        .map(|p| if p.stroke.is_none() { crate::boolean::normalize(&p.rings, FillRule::EvenOdd) } else { Vec::new() })
        .collect();
    let mut gone = vec![false; n];
    for i in 0..n {
        if pieces[i].stroke.is_some() {
            continue;
        }
        let b = pieces[i].bounds;
        let above: Vec<crate::geom::Polyline> = (i + 1..n)
            .filter(|&j| !clean[j].is_empty() && over(&pieces[j].bounds, &b))
            .flat_map(|j| clean[j].iter().cloned())
            .collect();
        if above.is_empty() {
            continue;
        }
        let left = crate::boolean::difference(&clean[i], FillRule::EvenOdd, &above);
        if left.is_empty() {
            gone[i] = true;
            continue;
        }
        reshape(&mut pieces[i], left, units);
    }
    let mut k = 0;
    pieces.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
}

/// Where no traced shape covers the picture (and it isn't the background
/// left out): a piece of the colour around it. The tracer drops what's
/// too small to keep or can't place, and cut apart or stacked, nothing
/// lies under it: the cloth would show. Hairline cracks between shapes
/// that meet are left (the stitches either side cover them).
/// (`units`: design units a pixel.)
fn fill_gaps(pieces: &mut [Piece], ground: &[crate::geom::Polyline], r: &Raster, units: f64) {
    let size = (f64::from(r.width), f64::from(r.height));
    let fills: Vec<(Vec<crate::geom::Polyline>, FillRule)> = pieces
        .iter()
        .filter(|p| p.stroke.is_none())
        .map(|p| (p.rings.clone(), FillRule::EvenOdd))
        .chain((!ground.is_empty()).then(|| (ground.to_vec(), FillRule::EvenOdd)))
        .collect();
    if fills.is_empty() {
        return;
    }
    let covered = crate::boolean::union(&fills);
    let (w, h) = (size.0 * units, size.1 * units);
    let frame = vec![vec![P::new(0.0, 0.0), P::new(w, 0.0), P::new(w, h), P::new(0.0, h)]];
    let open = crate::boolean::difference(&frame, FillRule::EvenOdd, &covered);
    let mut into: Vec<(usize, Vec<crate::geom::Polyline>)> = Vec::new();
    for part in crate::boolean::parts(&open, FillRule::EvenOdd) {
        let (area, width, parts, holes) = measure(&part);
        // (Hairlines, and specks smaller than a pixel or two.)
        if width < 0.12 || area < 0.05 {
            continue;
        }
        let mut bounds = crate::geom::Bounds::empty();
        for q in part.iter().flatten() {
            bounds.add(*q);
        }
        // (Reaching the picture's edge: its background, not a gap.)
        if bounds.min.x <= units || bounds.min.y <= units || bounds.max.x >= w - units || bounds.max.y >= h - units {
            continue;
        }
        let seen = neighbours(pieces, &part, width, |_| false);
        // The neighbour nearest the picture's own colour there (its mean,
        // a few thousand pixels at most), else the one round most of it.
        let mean = {
            let (x0, y0) = ((bounds.min.x / units).floor().max(0.0), (bounds.min.y / units).floor().max(0.0));
            let (x1, y1) = ((bounds.max.x / units).ceil().min(size.0), (bounds.max.y / units).ceil().min(size.1));
            let step = (((x1 - x0) * (y1 - y0) / 4000.0).sqrt()).max(1.0);
            let (mut sum, mut n, mut seen_through) = ([0.0f64; 3], 0.0, 0.0);
            let mut y = y0 + 0.5;
            while y < y1 {
                let mut x = x0 + 0.5;
                while x < x1 {
                    if crate::geom::point_inside(&part, FillRule::EvenOdd, P::new(x * units, y * units)) {
                        let px = r.pixel(x as u32, y as u32);
                        if px[3] < 128 {
                            seen_through += 1.0;
                        } else {
                            for c in 0..3 {
                                sum[c] += f64::from(px[c]);
                            }
                            n += 1.0;
                        }
                    }
                    x += step;
                }
                y += step;
            }
            // (Mostly see-through in the picture: nothing to sew there.)
            if seen_through > n {
                continue;
            }
            (n > 0.0).then(|| sum.map(|v| (v / n).round() as u8))
        };
        let pick = match mean {
            Some(m) => seen
                .iter()
                .min_by(|a, b| {
                    crate::formats::perceptual_distance(m, pieces[a.0].color)
                        .total_cmp(&crate::formats::perceptual_distance(m, pieces[b.0].color))
                })
                .map(|s| s.0),
            None => seen.iter().max_by_key(|s| s.1).map(|s| s.0),
        };
        let Some(j) = pick else { continue };
        let _ = (area, parts, holes);
        into.push((j, part));
    }
    merge_into(pieces, into, units);
}

/// Thin pieces that are the edge between two colours, anti-aliased (a
/// colour between theirs, or one of theirs nearly), sewn as the
/// neighbour nearest in colour, made one with it: too thin to sew on their own. Not left
/// out: pieces cut apart have nothing under them, and the cloth would
/// show in a line along the edge. A thin piece of a colour of its own (a
/// nostril, a fine dark line) stays as it is.
fn edge_slivers(pieces: &mut Vec<Piece>, thin: &[usize], units: f64) {
    if thin.is_empty() {
        return;
    }
    let dist = |a: [u8; 3], b: [u8; 3]| {
        a.iter()
            .zip(b)
            .map(|(&x, y)| (f64::from(x) - f64::from(y)).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let is_thin = {
        let mut v = vec![false; pieces.len()];
        for &i in thin {
            v[i] = true;
        }
        v
    };
    let mut into: Vec<(usize, Vec<crate::geom::Polyline>)> = Vec::new();
    let mut gone = vec![false; pieces.len()];
    for &i in thin {
        let p = &pieces[i];
        let seen = neighbours(pieces, &p.rings, p.width, |j| j == i || is_thin[j]);
        let total: usize = seen.iter().map(|s| s.1).sum();
        // Neighbours on a fair share of its outline.
        let near: Vec<usize> = seen.iter().filter(|s| s.1 * 6 >= total).map(|s| s.0).collect();
        let own = pieces[i].traced;
        let traced = |j: usize| pieces[j].traced;
        let edge = near.iter().any(|&a| dist(own, traced(a)) <= 40.0)
            || near.iter().enumerate().any(|(n, &a)| {
                near[n + 1..].iter().any(|&b| {
                    let (ca, cb) = (traced(a), traced(b));
                    dist(ca, own) + dist(own, cb) <= 1.1 * dist(ca, cb) + 10.0
                })
            });
        if !edge {
            continue;
        }
        if let Some(&j) = near.iter().min_by(|&&a, &&b| dist(own, traced(a)).total_cmp(&dist(own, traced(b)))) {
            into.push((j, pieces[i].rings.clone()));
            gone[i] = true;
        }
    }
    merge_into(pieces, into, units);
    let mut k = 0;
    pieces.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
}

#[allow(clippy::too_many_arguments)]
fn to_svg(
    t: &TraceResult,
    r: &Raster,
    mm: f64,
    threads: &[[u8; 3]],
    palette: (&[[u8; 3]], f64),
    remove_white: bool,
    stacked: bool,
    layered: bool,
    sewing_order: bool,
    speckle_mm: f64,
    method: &'static str,
    drawing: Option<LineDrawing>,
) -> Traced {
    use std::collections::HashMap;
    use std::fmt::Write as _;

    let (w, h) = (f64::from(r.width), f64::from(r.height));
    let units = mm * 10.0;
    let mut color_cache: HashMap<[u8; 3], [u8; 3]> = HashMap::new();
    let mut pieces: Vec<Piece> = Vec::with_capacity(t.paths.len());
    let white_ground = remove_white && white_background(r);
    for (k, p) in t.paths.iter().enumerate() {
        // White parts of lines (inside lettering, say) are background too.
        // (Within 30 levels of white, as the tracer's own Ignore White.)
        if white_ground && near_white(p.color) && p.stroke.is_some() {
            continue;
        }
        let bp = p.path.to_bezpath();
        if bp.elements().is_empty() {
            continue;
        }
        // A thread already in use if one is near, else the chart's nearest (cached per unique color).
        let c = *color_cache.entry(p.color).or_insert_with(|| {
            if !palette.0.is_empty() {
                let (n, d) = nearest_with_dist(p.color, palette.0);
                if d <= palette.1 {
                    n
                } else {
                    nearest_with_dist(p.color, threads).0
                }
            } else {
                nearest_with_dist(p.color, threads).0
            }
        });
        let bb = kurbo::Shape::bounding_box(&bp);
        let mut bounds = crate::geom::Bounds::empty();
        bounds.add(P::new(bb.x0 * units, bb.y0 * units));
        bounds.add(P::new(bb.x1 * units, bb.y1 * units));
        let (rings, area, width, parts, holes) = match p.stroke {
            Some(_) => (Vec::new(), 0.0, 0.0, 0, 0),
            None => {
                let rings = rings_of(&bp, units);
                let (area, width, parts, holes) = measure(&rings);
                (rings, area, width, parts, holes)
            }
        };
        pieces.push(Piece {
            k,
            color: c,
            traced: p.color,
            pixels: p.pixels,
            path: bp,
            stroke: p.stroke.map(|sw| (sw, p.square_caps)),
            rings,
            bounds,
            area,
            width,
            parts,
            holes,
            role: Role::Area,
            satin: false,
            angle: None,
        });
    }
    // Shapes laid one over another, cut apart where one covers another
    // (stacked tracing keeps them whole).
    if layered && !stacked {
        cut_apart(&mut pieces, units);
    }
    // The white background left out (what was white in it is a hole now).
    let mut ground: Vec<crate::geom::Polyline> = Vec::new();
    if white_ground {
        pieces.retain_mut(|p| {
            let white = p.stroke.is_none() && is_white(p.traced);
            if white {
                ground.append(&mut p.rings);
            }
            !white
        });
    }
    // Narrower than half a speck, and no bigger than a few specks: maybe
    // the edge between two colours, anti-aliased (`edge_slivers`).
    // (Half a millimetre at least, however small the specks kept: a blend
    // that thin is no detail, and can't be sewn on its own. Specks all
    // kept, at 0, these are too.)
    let sliver = if speckle_mm > 0.0 { speckle_mm.max(1.0) } else { 0.0 };
    let thin: Vec<usize> = (0..pieces.len())
        .filter(|&i| {
            let p = &pieces[i];
            p.stroke.is_none() && p.width < 0.5 * sliver && p.area < 3.0 * sliver
        })
        .collect();
    edge_slivers(&mut pieces, &thin, units);
    fill_gaps(&mut pieces, &ground, r, units);
    let pieces = if sewing_order { arrange(pieces, stacked) } else { pieces };

    let mut svg = String::with_capacity(128 + pieces.len() * 128);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.2}mm\" height=\"{:.2}mm\" viewBox=\"0 0 {w} {h}\">",
        w * mm,
        h * mm,
    );
    let mut used: Vec<([u8; 3], usize)> = Vec::new();
    let (mut shapes, mut lines) = (0, 0);
    for p in &pieces {
        let c = p.color;
        match used.iter_mut().find(|(u, _)| *u == c) {
            Some(u) => u.1 += p.pixels,
            None => used.push((c, p.pixels)),
        }
        let k = p.k;
        match p.stroke {
            Some((sw, square)) => {
                lines += 1;
                let cap = if square { "square" } else { "round" };
                let _ = write!(svg, "  <path id=\"trace_line_{k}");
                let sw = match drawing {
                    Some(LineDrawing { satin_mm: Some(width), .. }) => {
                        let _ = write!(svg, "_satin_w={width:.2}");
                        width / mm
                    }
                    Some(_) => {
                        svg.push_str("_run");
                        0.4 / mm
                    }
                    None => sw,
                };
                svg.push_str("\" d=\"");
                write_svg_d(&mut svg, &p.path);
                let _ = writeln!(
                    svg,
                    "\" fill=\"none\" stroke=\"#{:02x}{:02x}{:02x}\" stroke-width=\"{sw:.2}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\"/>",
                    c[0], c[1], c[2]
                );
            }
            None => {
                shapes += 1;
                let mut id = format!("trace_{k}");
                if p.satin {
                    id.push_str("_satin");
                } else if let Some(a) = p.angle {
                    let _ = write!(id, "_a={a}");
                }
                let _ = write!(svg, "  <path id=\"{id}\" d=\"");
                write_svg_d(&mut svg, &p.path);
                let _ = writeln!(
                    svg,
                    "\" fill=\"#{:02x}{:02x}{:02x}\" fill-rule=\"evenodd\"/>",
                    c[0], c[1], c[2]
                );
            }
        }
    }
    svg.push_str("</svg>\n");
    used.sort_by_key(|u| std::cmp::Reverse(u.1));
    Traced {
        svg,
        colors: used.into_iter().map(|u| u.0).collect(),
        shapes,
        lines,
        method,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_cut_down_to_its_subject() {
        // A 40 × 20 red block in a 200 × 200 white square, off to one side.
        let r = Raster::from_fn(200, 200, |x, y| {
            if (120..160).contains(&x) && (30..50).contains(&y) { [200, 20, 20, 255] } else { [252, 252, 250, 255] }
        });
        let (png, (w, h)) = crop_to_subject(&r.encode_png()).unwrap();
        // A margin of a twentieth of the subject's longer side (2 px) each way.
        assert_eq!((w, h), (39 + 4 + 1, 19 + 4 + 1));
        let back = Raster::decode(&png).unwrap();
        assert_eq!(back.pixel(0, 0)[0], 252);
        assert_eq!(back.pixel(w / 2, h / 2), [200, 20, 20, 255]);
        // All white: left whole.
        let blank = Raster::from_fn(50, 30, |_, _| [255, 255, 255, 255]);
        assert_eq!(crop_to_subject(&blank.encode_png()).unwrap().1, (50, 30));
    }

    /// A red disc and a blue bar on white, drawn in code.
    fn logo(w: u32, h: u32) -> Image {
        let raster = Raster::from_fn(w, h, |x, y| {
            let (fx, fy) = (x as f64 - w as f64 * 0.35, y as f64 - h as f64 * 0.5);
            if fx * fx + fy * fy < (h as f64 * 0.3).powi(2) {
                [220, 30, 40, 255]
            } else if x > w * 7 / 10 && x < w * 9 / 10 && y > h / 5 && y < h * 4 / 5 {
                [20, 60, 200, 255]
            } else {
                [255, 255, 255, 255]
            }
        });
        Image { raster }
    }

    #[test]
    fn an_image_is_made_as_wide_as_fits_most_of_the_hoop() {
        // Wide, the hoop's width decides; tall, its height.
        assert_eq!(logo(300, 200).width_for((100.0, 100.0)), 80.0);
        assert_eq!(logo(200, 300).width_for((100.0, 100.0)), 53.5);
        assert_eq!(logo(300, 200).width_for((260.0, 160.0)), 192.0);
        assert_eq!(logo(300, 200).width_for((130.0, 180.0)), 104.0);
    }

    #[test]
    fn a_colour_near_a_palette_thread_becomes_it_and_a_far_one_stays_its_own() {
        // The logo's red is a shade off the palette's; its blue is far from it.
        let o = TraceOptions {
            palette: vec![[200, 20, 35]],
            ..Default::default()
        };
        let t = trace(&logo(200, 100), &o).unwrap();
        assert!(t.colors.contains(&[200, 20, 35]), "{:?}", t.colors);
        assert!(!t.colors.contains(&[220, 30, 40]));
        assert!(
            t.colors.iter().any(|c| c[2] > 150),
            "the blue is kept: {:?}",
            t.colors
        );
        // Out of reach: the red keeps its own colour.
        let near = TraceOptions {
            palette_reach: 0.5,
            ..o
        };
        let t = trace(&logo(200, 100), &near).unwrap();
        assert!(!t.colors.contains(&[200, 20, 35]), "{:?}", t.colors);
    }

    #[test]
    fn a_flat_logo_traces_to_its_colours_at_the_asked_size() {
        let t = trace(&logo(200, 100), &TraceOptions::default()).unwrap();
        assert_eq!(t.method, "flat logo");
        assert_eq!(t.colors.len(), 2, "{:?}", t.colors);
        assert_eq!(t.shapes, 2);
        assert!(
            t.svg.contains("width=\"80.00mm\" height=\"40.00mm\""),
            "{}",
            t.svg
        );
        // It opens as a document with two filled objects.
        let d = crate::document::Document::from_svg(&t.svg, "logo", None).unwrap();
        assert_eq!(d.shapes.len(), 2);
        let b = crate::svg::shapes_bounds(&d.shapes);
        assert!(b.width() > 400.0 && b.width() < 800.0, "{b:?}");
    }

    #[test]
    fn colours_snap_to_the_threads_given() {
        let threads = vec![[0, 0, 0], [200, 0, 0], [0, 0, 180]];
        let o = TraceOptions {
            threads: threads.clone(),
            ..TraceOptions::default()
        };
        let t = trace(&logo(200, 100), &o).unwrap();
        assert!(
            t.colors.iter().all(|c| threads.contains(c)),
            "{:?}",
            t.colors
        );
        assert!(t.svg.contains("#c80000") && t.svg.contains("#0000b4"));
    }

    #[test]
    fn keeping_the_background_traces_white_too() {
        let o = TraceOptions {
            remove_background: false,
            ..TraceOptions::default()
        };
        let t = trace(&logo(200, 100), &o).unwrap();
        assert!(t.colors.contains(&[255, 255, 255]), "{:?}", t.colors);
    }

    #[test]
    fn thin_lines_become_stroked_lines() {
        // A 3 px black line on white, with a solid block.
        let raster = Raster::from_fn(200, 100, |x, y| {
            if (48..51).contains(&y) && (10..120).contains(&x) {
                [0, 0, 0, 255]
            } else if (160..164).contains(&x) && (30..70).contains(&y) {
                // A thin white bar cut into the block: background, not a line.
                [255, 255, 255, 255]
            } else if x > 140 && x < 190 && y > 20 && y < 80 {
                [0, 0, 0, 255]
            } else {
                [255, 255, 255, 255]
            }
        });
        let o = TraceOptions {
            lines: true,
            // 200 px = 80 mm: 3 px is 1.2 mm.
            line_width_mm: 2.0,
            ..TraceOptions::default()
        };
        let t = trace(&Image { raster }, &o).unwrap();
        assert!(t.lines >= 1, "{}", t.svg);
        assert!(
            !t.colors.iter().any(|c| c.iter().all(|&v| v > 200)),
            "no white lines: {:?}",
            t.colors
        );
        assert!(t.shapes >= 1, "{}", t.svg);
        let d = crate::document::Document::from_svg(&t.svg, "lines", None).unwrap();
        assert!(
            d.shapes
                .iter()
                .any(|s| matches!(s.geometry, crate::svg::Geometry::Stroke { .. }))
        );
    }

    #[test]
    fn a_photo_is_posterized_not_refused() {
        let raster = Raster::from_fn(96, 64, |x, y| {
            [(x * 2) as u8, (255 - y * 3) as u8, ((x + y) * 2) as u8, 255]
        });
        let o = TraceOptions {
            colors: 4,
            remove_background: false,
            ..TraceOptions::default()
        };
        let t = trace(&Image { raster }, &o).unwrap();
        assert_eq!(t.method, "posterized");
        assert!(
            !t.colors.is_empty() && t.colors.len() <= 4,
            "{:?}",
            t.colors
        );
    }

    #[test]
    fn posterized_detail_controls_the_width_of_features_along_a_shared_edge() {
        // Two shaded regions, with 1, 3 and 12 px teeth attached to the
        // dark one. None are separate specks. Probe the actual fills,
        // since fewer anchors alone needn't change what's sewn.
        let image = Image {
            raster: Raster::from_fn(480, 320, |x, y| {
                let tooth = x == 100 || (200..203).contains(&x) || (300..312).contains(&x);
                let shade = (x / 6) as u8;
                let v = if y < 150 || tooth && y < 190 { shade } else { 170 + shade };
                [v, v, v, 255]
            }),
        };
        let teeth = |detail, width_mm| {
            let traced = trace(&image, &TraceOptions {
                colors: 2,
                remove_background: false,
                detail,
                width_mm,
                ..Default::default()
            }).unwrap();
            assert_eq!(traced.method, "posterized");
            assert_eq!(traced.colors.len(), 2);
            let doc = crate::document::Document::from_svg(&traced.svg, "teeth", None).unwrap();
            let bounds = fill_bounds(&doc);
            let scale = bounds.width() / 480.;
            [100.5, 201.5, 306.].map(|x| {
                let p = bounds.min + P::new(x * scale, 170. * scale);
                let mut colors = doc.shapes.iter().filter_map(|s| match &s.geometry {
                    crate::svg::Geometry::Fill { rings, rule } if crate::geom::point_inside(rings, *rule, p) => Some(s.color),
                    _ => None,
                });
                let color = colors.next().expect("no gap along the edge");
                assert!(colors.next().is_none(), "no overlap along the edge");
                color[0] < 128
            })
        };
        assert_eq!(teeth(0., 40.), [false, false, true]);
        assert_eq!(teeth(60., 40.), [false, true, true]);
        assert_eq!(teeth(100., 40.), [true, true, true]);
        // Enlarging the design makes the same three pixels wide enough to sew.
        assert_eq!(teeth(0., 120.), [false, true, true]);
    }

    /// A badge: a dark ring round it all, a red disc and two blue bars
    /// inside, on white.
    fn badge(n: u32) -> Image {
        let c = n as f64 / 2.0;
        let raster = Raster::from_fn(n, n, |x, y| {
            let (fx, fy) = (x as f64 - c, y as f64 - c);
            let r = fx.hypot(fy);
            if (0.40 * n as f64..0.44 * n as f64).contains(&r) {
                [30, 20, 60, 255]
            } else if r < 0.15 * n as f64 {
                [220, 30, 40, 255]
            } else if (fx.abs() > 0.2 * n as f64 && fx.abs() < 0.3 * n as f64) && fy.abs() < 0.2 * n as f64 {
                [20, 60, 200, 255]
            } else {
                [255, 255, 255, 255]
            }
        });
        Image { raster }
    }

    #[test]
    fn a_border_round_the_rest_is_sewn_last_and_each_thread_once() {
        let t = trace(&badge(400), &TraceOptions::default()).unwrap();
        let doc = crate::document::Document::from_svg(&t.svg, "badge", None).unwrap();
        let d = doc.plan();
        let blocks: Vec<[u8; 3]> = d.blocks.iter().map(|b| b.color).collect();
        assert_eq!(blocks.len(), 3, "a block a thread: {blocks:?}");
        assert!(blocks.last().unwrap()[2] < 100 && blocks.last().unwrap()[0] < 80, "the dark ring last: {blocks:?}");
        // The two blue bars, apart: one object.
        let blue = doc.shapes.iter().filter(|s| s.color[2] > 150).count();
        assert_eq!(blue, 1, "{}", t.svg);
    }

    #[test]
    fn without_the_sewing_order_each_piece_is_its_own_object_as_traced() {
        let o = TraceOptions { sewing_order: false, ..Default::default() };
        let t = trace(&badge(400), &o).unwrap();
        let doc = crate::document::Document::from_svg(&t.svg, "badge", None).unwrap();
        let blue = doc.shapes.iter().filter(|s| s.color[2] > 150).count();
        assert_eq!(blue, 2, "the two bars apart: {}", t.svg);
        assert!(!t.svg.contains("_satin") && !t.svg.contains("_a="));
    }

    #[test]
    fn auto_colors_give_a_gradient_a_sewable_few_threads() {
        // Hue all the way round, left to right: no flat colours at all.
        let raster = Raster::from_fn(300, 120, |x, y| {
            let h = x as f64 / 300.0 * 6.0;
            let v = 0.5 + 0.5 * (y as f64 / 120.0);
            let f = |k: f64| (((k + h) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * v * 255.0;
            [f(0.0) as u8, f(4.0) as u8, f(2.0) as u8, 255]
        });
        let t = trace(&Image { raster }, &TraceOptions::default()).unwrap();
        assert!(t.colors.len() <= AUTO_THREADS as usize, "{:?}", t.colors);
    }

    /// Every filled outline's box.
    fn fill_bounds(doc: &crate::document::Document) -> crate::geom::Bounds {
        let mut b = crate::geom::Bounds::empty();
        for s in &doc.shapes {
            if let crate::svg::Geometry::Fill { rings, .. } = &s.geometry {
                for p in rings.iter().flatten() {
                    b.add(*p);
                }
            }
        }
        b
    }

    /// A face on blue: a skin disc, two white eyes with dark pupils.
    fn face_on_blue(n: u32) -> Image {
        let c = n as f64 / 2.0;
        let raster = Raster::from_fn(n, n, |x, y| {
            let (fx, fy) = (x as f64 - c, y as f64 - c);
            let eye = |ex: f64| ((fx - ex).hypot(fy + 0.08 * n as f64), (fx - ex).hypot(fy + 0.08 * n as f64) < 0.04 * n as f64);
            let (l, r) = (eye(-0.15 * n as f64), eye(0.15 * n as f64));
            if l.1 || r.1 {
                [20, 20, 30, 255]
            } else if l.0 < 0.09 * n as f64 || r.0 < 0.09 * n as f64 {
                [255, 255, 255, 255]
            } else if fx.hypot(fy) < 0.4 * n as f64 {
                [240, 200, 170, 255]
            } else {
                [60, 220, 255, 255]
            }
        });
        Image { raster }
    }

    #[test]
    fn white_on_a_picture_with_a_coloured_background_is_sewn_in_white() {
        // (Remove white background takes the background only: eyes stay.)
        let t = trace(&face_on_blue(400), &TraceOptions::default()).unwrap();
        assert!(t.colors.contains(&[255, 255, 255]), "{:?}", t.colors);
        let doc = crate::document::Document::from_svg(&t.svg, "face", None).unwrap();
        // The eyes' white sits where the eyes are, nothing under it.
        let at = |x: f64, y: f64| {
            let p = P::new(x, y);
            doc.shapes
                .iter()
                .filter(|s| match &s.geometry {
                    crate::svg::Geometry::Fill { rings, rule } => crate::geom::point_inside(rings, *rule, p),
                    _ => false,
                })
                .map(|s| s.color)
                .collect::<Vec<_>>()
        };
        let b = fill_bounds(&doc);
        let (cx, cy) = (b.center().x, b.center().y);
        let w = b.width();
        // (Left eye's white, beside its pupil.)
        let white = at(cx - 0.15 * w - 0.065 * w, cy - 0.08 * w);
        assert_eq!(white, vec![[255, 255, 255]], "only white there: {white:?}");
    }

    #[test]
    fn white_inside_a_logo_on_white_is_a_hole() {
        // A black ring on white: its middle is the cloth, not black, not white thread.
        let n = 300;
        let raster = Raster::from_fn(n, n, |x, y| {
            let r = (x as f64 - 150.0).hypot(y as f64 - 150.0);
            if (60.0..100.0).contains(&r) { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
        });
        let t = trace(&Image { raster }, &TraceOptions::default()).unwrap();
        assert_eq!(t.colors, vec![[0, 0, 0]], "{:?}", t.colors);
        let doc = crate::document::Document::from_svg(&t.svg, "ring", None).unwrap();
        let c = fill_bounds(&doc).center();
        assert!(doc.shapes.iter().all(|s| match &s.geometry {
            crate::svg::Geometry::Fill { rings, rule } => !crate::geom::point_inside(rings, *rule, c),
            _ => true,
        }));
    }

    #[test]
    fn shaded_art_is_posterized_not_flat_logo() {
        // Flat discs in nine colours on blue: more than a logo's handful.
        const DISCS: [[u8; 4]; 9] = [
            [230, 40, 40, 255],
            [250, 160, 30, 255],
            [250, 230, 40, 255],
            [60, 180, 60, 255],
            [20, 90, 40, 255],
            [150, 60, 200, 255],
            [240, 120, 200, 255],
            [120, 70, 30, 255],
            [20, 20, 20, 255],
        ];
        let raster = Raster::from_fn(450, 150, |x, y| {
            let inside = ((x % 50) as f64 - 25.0).hypot(y as f64 - 75.0) < 20.0;
            if inside { DISCS[(x / 50) as usize] } else { [40, 40, 200, 255] }
        });
        let t = trace(&Image { raster }, &TraceOptions::default()).unwrap();
        assert_eq!(t.method, "posterized", "{:?}", t.colors);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(trace_bytes(b"not an image", &TraceOptions::default()).is_err());
    }
}
