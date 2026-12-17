//! Photo stitching: stitches made straight from a photograph's light and
//! dark, where tracing would flatten it into a few patches of one fill.
//!
//! Flash is one thread in parallel rows across the whole picture. Where
//! the photo is dark a row is a satin as wide as the rows are apart, so
//! the rows close up into solid thread. As it lightens the satin narrows,
//! then (a satin can only be so narrow) opens up into a looser and looser
//! zigzag, and where the photo is lightest it's a running stitch. The
//! rows are one line of sewing, joined along the picture's edge: no jumps,
//! no trims. Seen from a little way off it reads as an engraving of the
//! photo.
//!
//! A photo in a design is an object ([`crate::params::Kind::Photo`]): its
//! shape is the picture's frame, its picture is kept in the design, and
//! its rows are sewn anew ([`sew_frame`]) at whatever size the frame is
//! each time the design is planned. The picture is decoded once
//! ([`picture`]), not at each plan.
//!
//! [`flash`] sews an image file straight to needle points (a machine
//! file's worth, as [`crate::formats::read`] reads one): a design of
//! manual stitches.

use crate::issue_text::say;
use crate::document::references::ReferenceSource;
use crate::formats::read::{StitchBlock, StitchFile};
use crate::geom::{Banded, FillRule, P, Polyline};
use crate::trace::Image;
use anyhow::{Result, anyhow, bail};
use std::sync::{Arc, Mutex};

/// How a photo is sewn as Flash rows. Lengths are millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct FlashOptions {
    /// Width of the sewn picture.
    pub width_mm: f64,
    /// Which way the rows run, degrees (0 = across, 90 = up and down).
    pub angle: f64,
    /// How far apart the rows are: closer shows more of the photo, in
    /// more stitches.
    pub spacing_mm: f64,
    /// −100 to 100: flatter, or starker, than the photo's own light and
    /// dark (which are stretched to the whole range first).
    pub contrast: f64,
    /// Sewn on dark cloth in a light thread: the thread is the photo's
    /// light, where on light cloth it's its dark.
    pub dark_fabric: bool,
    pub thread: [u8; 3],
    /// A zigzag's stitches, one side to the next along the row: a
    /// satin's spacing.
    pub density_mm: f64,
    /// A running stitch's length, where the photo is light.
    pub run_mm: f64,
    /// A zigzag is never narrower than this: where the photo is lighter
    /// than that sews, its stitches are further apart instead.
    pub min_width_mm: f64,
    /// How much cloth a thread hides, across it.
    pub thread_mm: f64,
    /// How thread on cloth darkens with coverage: 1 covers in proportion
    /// to the photo's (gamma-encoded) darkness, 2.2 in proportion to the
    /// light it should reflect. More sews midtones heavier.
    pub gamma: f64,
    /// Leave the photo's background bare, the rows sewing its subject
    /// alone: what's see-through in it or, when nothing is, the plain
    /// surround its edges are in.
    pub remove_background: bool,
    /// How unlike its edges the photo can be and still be background, 0
    /// to 1: more takes more of it away.
    pub background_tolerance: f64,
}

impl Default for FlashOptions {
    fn default() -> Self {
        FlashOptions {
            width_mm: 100.0,
            angle: 0.0,
            spacing_mm: 1.6,
            contrast: 0.0,
            dark_fabric: false,
            thread: [0x1d, 0x22, 0x38],
            density_mm: 0.45,
            run_mm: 2.5,
            min_width_mm: 0.5,
            thread_mm: 0.35,
            gamma: 1.0,
            remove_background: false,
            background_tolerance: 0.3,
        }
    }
}

impl FlashOptions {
    /// How a photo object is sewn, by its settings (see
    /// [`crate::params::Kind::Photo`]): what isn't said is as a photo
    /// first comes in. Its size is its frame's, and its thread its own.
    pub fn of(p: &crate::params::Params) -> FlashOptions {
        let d = FlashOptions::default();
        FlashOptions {
            angle: p.angle.unwrap_or(d.angle),
            spacing_mm: p.spacing.unwrap_or(d.spacing_mm).clamp(*SPACING_MM.start(), *SPACING_MM.end()),
            contrast: p.contrast.unwrap_or(d.contrast),
            dark_fabric: p.dark.unwrap_or(d.dark_fabric),
            remove_background: p.no_background.unwrap_or(d.remove_background),
            background_tolerance: p.tolerance.unwrap_or(d.background_tolerance),
            ..d
        }
    }

    /// The settings that say this of a photo object: the other way of
    /// [`FlashOptions::of`].
    pub fn params(&self) -> crate::params::Params {
        crate::params::Params {
            kind: Some(crate::params::Kind::Photo),
            angle: Some(self.angle),
            spacing: Some(self.spacing_mm),
            contrast: Some(self.contrast),
            dark: Some(self.dark_fabric),
            no_background: Some(self.remove_background),
            tolerance: self.remove_background.then_some(self.background_tolerance),
            ..Default::default()
        }
    }
}

/// A photo as stitches: an SVG of manual stitches, in millimetres.
#[derive(Clone, Debug)]
pub struct Photo {
    pub svg: String,
    pub thread: [u8; 3],
    pub stitches: usize,
    pub rows: usize,
    /// Cuts of the thread: none, unless the background's left bare and
    /// the subject is in more pieces than one line can sew.
    pub trims: usize,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// The thread a photo is sewn in on dark cloth, until it's given another
/// (on light cloth, [`FlashOptions::default`]'s dark one).
pub const LIGHT_THREAD: [u8; 3] = [0xf0, 0xf0, 0xf0];
/// The most stitches a photo may come to before it's refused.
const MAX_STITCHES: usize = 400_000;
/// Rows closer than this can't be sewn as rows; further apart than this
/// they stop reading as a picture.
pub const SPACING_MM: std::ops::RangeInclusive<f64> = 0.8..=4.0;
/// The most cells a picture is kept as (see [`Picture`]): more than rows
/// 0.8 mm apart can show of it across a 400 mm hoop.
const PICTURE_CELLS: usize = 1 << 20;
/// How many pictures stay decoded (see [`picture`]), and how many sizes
/// of each one's tones.
const PICTURES: usize = 6;
const TONES: usize = 4;
/// How finely a row is walked, mm.
const FINE: f64 = 0.1;
/// With the background left bare: a row runs on over a gap in the subject
/// shorter than this, a bit of subject shorter than this isn't sewn, and
/// nor is a piece of it with less than this much row in all.
const GAP_MM: f64 = 1.5;
const BIT_MM: f64 = 1.5;
const PIECE_MM: f64 = 8.0;
/// How much narrower than its needle's swing a satin lies once sewn: the
/// thread pulls it in. A full row is sewn that much wider, to still meet
/// the next.
const PULL_MM: f64 = 0.15;
/// The photo's darkest tenth is all one tone: solid thread on light cloth
/// (rows that nearly touch show its small differences as blotches, not as
/// shading), bare cloth on dark (where they'd be ripples in rows that
/// should run straight).
const SOLID_FROM: f64 = 0.9;

/// A picture as cells: each cell's color over white, and how solid it is.
struct Grid {
    w: usize,
    h: usize,
    rgb: Vec<[f32; 3]>,
    alpha: Vec<f32>,
}

impl Grid {
    /// The image, a cell to a pixel: or, of an image with more pixels
    /// than [`PICTURE_CELLS`], about that many cells.
    fn of(img: &Image) -> Grid {
        let (iw, ih) = img.size();
        let (iw, ih) = (iw.max(1) as usize, ih.max(1) as usize);
        let fit = (PICTURE_CELLS as f64 / (iw * ih) as f64).sqrt().min(1.0);
        let (w, h) = (((iw as f64 * fit) as usize).max(1), ((ih as f64 * fit) as usize).max(1));
        Grid::averaged((iw, ih), (w, h), |i| Self::pixel(img, i))
    }

    fn pixel(img: &Image, i: usize) -> ([f64; 3], f64) {
        let p = &img.rgba()[i * 4..][..4];
        let a = f64::from(p[3]) / 255.0;
        ([0, 1, 2].map(|c| f64::from(p[c]) / 255.0 * a + (1.0 - a)), a)
    }

    /// Its cells averaged into `w` by `h` of them.
    fn reduced(&self, w: usize, h: usize) -> Grid {
        Grid::averaged((self.w, self.h), (w, h), |i| (self.rgb[i].map(f64::from), f64::from(self.alpha[i])))
    }

    /// `from` cells (each its color and how solid it is, as `at` gives
    /// them, row by row) averaged into `to` cells.
    fn averaged(from: (usize, usize), to: (usize, usize), at: impl Fn(usize) -> ([f64; 3], f64)) -> Grid {
        let ((iw, ih), (w, h)) = (from, to);
        // If either axis upsamples (e.g. a 1-pixel-wide image), sample nearest
        // source cells so no target cell is left empty (white).
        if w > iw || h > ih {
            let mut rgb = Vec::with_capacity(w * h);
            let mut alpha = Vec::with_capacity(w * h);
            for gy in 0..h {
                let sy = (gy * ih / h).min(ih - 1);
                for gx in 0..w {
                    let sx = (gx * iw / w).min(iw - 1);
                    let (c, a) = at(sy * iw + sx);
                    rgb.push([c[0] as f32, c[1] as f32, c[2] as f32]);
                    alpha.push(a as f32);
                }
            }
            return Grid { w, h, rgb, alpha };
        }
        let mut sum = vec![[0f64; 4]; w * h];
        let mut n = vec![0u32; w * h];
        for y in 0..ih {
            let gy = (y * h / ih).min(h - 1);
            for x in 0..iw {
                let gx = (x * w / iw).min(w - 1);
                let (rgb, a) = at(y * iw + x);
                let cell = &mut sum[gy * w + gx];
                for c in 0..3 {
                    cell[c] += rgb[c];
                }
                cell[3] += a;
                n[gy * w + gx] += 1;
            }
        }
        let mean = |i: usize, c: usize| if n[i] == 0 { 1.0 } else { (sum[i][c] / f64::from(n[i])) as f32 };
        Grid {
            w,
            h,
            rgb: (0..w * h).map(|i| [mean(i, 0), mean(i, 1), mean(i, 2)]).collect(),
            alpha: (0..w * h).map(|i| mean(i, 3)).collect(),
        }
    }

    /// How dark each cell is, stretched so the lightest of those `kept`
    /// is 0 and the darkest 1: the picture sewn `size_mm` (across, down).
    fn tone(&self, kept: Option<&[bool]>, size_mm: (f64, f64)) -> Tone {
        let mut v: Vec<f32> = self
            .rgb
            .iter()
            .map(|c| 1.0 - (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]))
            .collect();
        // (A photo seldom has true black or white in it: its own range,
        // but for a hundredth at each end, is the whole of the thread's.)
        let mut sorted: Vec<f32> = match kept {
            Some(k) => v.iter().zip(k).filter(|p| *p.1).map(|p| *p.0).collect(),
            None => v.clone(),
        };
        if !sorted.is_empty() {
            sorted.sort_by(f32::total_cmp);
            let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
            let (lo, hi) = (at(0.01), at(0.99));
            if hi - lo > 0.05 {
                for d in &mut v {
                    *d = ((*d - lo) / (hi - lo)).clamp(0.0, 1.0);
                }
            }
        }
        Tone { w: self.w, h: self.h, v, width_mm: size_mm.0, height_mm: size_mm.1 }
    }

    /// Which cells are the photo's subject. What's see-through isn't; in
    /// a photo with nothing see-through, nor is the plain surround: what's
    /// reached from the picture's edges through cells like its top edge
    /// and upper sides (a portrait's shoulders go off the bottom), each
    /// like the one before it, to within `tolerance` (0 to 1).
    /// Also return the size of the largest connected piece.
    fn subject(&self, tolerance: f64) -> (Vec<bool>, usize) {
        let (w, h) = (self.w, self.h);
        let clear = self.alpha.iter().filter(|&&a| a < 0.5).count();
        let mut keep: Vec<bool> = if clear * 200 > w * h {
            self.alpha.iter().map(|&a| a >= 0.5).collect()
        } else {
            let t = tolerance.clamp(0.0, 1.0) as f32;
            // (Unlike the surround as a whole by up to `far`; unlike the
            // cell it's reached from by up to `near`, so shading across
            // the surround is followed and an edge isn't crossed.)
            let (far, near) = (0.05 + 0.35 * t, 0.015 + 0.065 * t);
            let unlike = |a: [f32; 3], b: [f32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
            let mut edge: Vec<[f32; 3]> = (0..w).map(|x| self.rgb[x]).collect();
            for y in 0..h / 2 {
                edge.push(self.rgb[y * w]);
                edge.push(self.rgb[y * w + w - 1]);
            }
            let mut like = [0f32; 3];
            for (c, l) in like.iter_mut().enumerate() {
                let mut one: Vec<f32> = edge.iter().map(|e| e[c]).collect();
                one.sort_by(f32::total_cmp);
                *l = one[one.len() / 2];
            }
            let mut back = vec![false; w * h];
            let mut todo: Vec<usize> = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    if (x == 0 || y == 0 || x == w - 1 || y == h - 1) && unlike(self.rgb[i], like) < far {
                        back[i] = true;
                        todo.push(i);
                    }
                }
            }
            while let Some(i) = todo.pop() {
                let (x, y) = (i % w, i / w);
                let mut go = |j: usize| {
                    if !back[j] && unlike(self.rgb[j], like) < far && unlike(self.rgb[j], self.rgb[i]) < near {
                        back[j] = true;
                        todo.push(j);
                    }
                };
                if x > 0 {
                    go(i - 1);
                }
                if x + 1 < w {
                    go(i + 1);
                }
                if y > 0 {
                    go(i - w);
                }
                if y + 1 < h {
                    go(i + w);
                }
            }
            back.iter().map(|&b| !b).collect()
        };
        // Its edge smoothed: a cell is what most of those round it are.
        for _ in 0..2 {
            let was = keep.clone();
            for y in 0..h {
                for x in 0..w {
                    let (mut on, mut all) = (0, 0);
                    for yy in y.saturating_sub(1)..(y + 2).min(h) {
                        for xx in x.saturating_sub(1)..(x + 2).min(w) {
                            all += 1;
                            on += usize::from(was[yy * w + xx]);
                        }
                    }
                    keep[y * w + x] = on * 2 > all;
                }
            }
        }
        // Bits of the surround the edges didn't reach (past a shadow, in
        // a fold of a curtain) aren't the subject: what's left in pieces
        // is its biggest piece, and those at least a tenth its size.
        let mut piece = vec![usize::MAX; w * h];
        let mut sizes: Vec<usize> = Vec::new();
        for start in 0..w * h {
            if !keep[start] || piece[start] != usize::MAX {
                continue;
            }
            let id = sizes.len();
            let mut size = 0;
            let mut todo = vec![start];
            piece[start] = id;
            while let Some(i) = todo.pop() {
                size += 1;
                let (x, y) = (i % w, i / w);
                let next = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < w).then(|| i + 1),
                    (y > 0).then(|| i - w),
                    (y + 1 < h).then(|| i + w),
                ];
                for j in next.into_iter().flatten() {
                    if keep[j] && piece[j] == usize::MAX {
                        piece[j] = id;
                        todo.push(j);
                    }
                }
            }
            sizes.push(size);
        }
        let largest = sizes.iter().copied().max().unwrap_or(0);
        let least = largest / 10;
        for i in 0..w * h {
            if keep[i] && sizes[piece[i]] < least {
                keep[i] = false;
            }
        }
        (keep, largest)
    }
}

/// A starting choice for the Photo checkbox. Sample at most 64 × 64 pixels
/// on open, using the same edge fill and island cleanup as the sewn preview.
pub fn suggest_remove_background(img: &Image) -> bool {
    let (iw, ih) = img.size();
    let (iw, ih) = (iw as usize, ih as usize);
    let (w, h) = (iw.min(64), ih.min(64));
    if w < 8 || h < 8 {
        return false;
    }
    let grid = Grid::averaged((w, h), (w, h), |i| {
        let x = (i % w) * (iw - 1) / (w - 1);
        let y = (i / w) * (ih - 1) / (h - 1);
        Grid::pixel(img, y * iw + x)
    });
    let (keep, largest) = grid.subject(FlashOptions::default().background_tolerance);
    let area = keep.iter().filter(|&&on| on).count();
    // Require a substantial subject with one dominant piece. Repeated
    // patterns and a scattering of islands aren't enough on their own.
    if largest * 50 < w * h || largest * 2 <= area || area * 5 > w * h * 4 {
        return false;
    }
    // At least four fifths of the perimeter should be background.
    let edge = (0..w).flat_map(|x| [x, (h - 1) * w + x])
        .chain((1..h - 1).flat_map(|y| [y * w, y * w + w - 1]));
    edge.filter(|&i| keep[i]).count() * 5 <= 2 * (w + h - 2)
}

/// How dark the picture is, 0 (white: bare cloth) to 1 (black: solid
/// thread), on a grid a little finer than the rows that will sew it.
#[derive(Clone, Debug)]
pub struct Tone {
    w: usize,
    h: usize,
    v: Vec<f32>,
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Tone {
    /// A tone of its own values, row by row (for tests and drawings).
    pub fn from_values(w: usize, h: usize, v: Vec<f32>, width_mm: f64) -> Tone {
        assert_eq!(v.len(), w * h);
        Tone { w, h, v, width_mm, height_mm: width_mm * h as f64 / w as f64 }
    }

    /// The darkness at a point of the sewn picture (mm from its top left).
    pub fn at(&self, x: f64, y: f64) -> f64 {
        // (A cell's value is its middle's.)
        let fx = (x / self.width_mm * self.w as f64 - 0.5).clamp(0.0, (self.w - 1) as f64);
        let fy = (y / self.height_mm * self.h as f64 - 0.5).clamp(0.0, (self.h - 1) as f64);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
        let g = |x: usize, y: usize| f64::from(self.v[y * self.w + x]);
        let top = g(x0, y0) * (1.0 - tx) + g(x1, y0) * tx;
        let bottom = g(x0, y1) * (1.0 - tx) + g(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

/// Lines of sewing: each one's needle points, mm from the picture's top
/// left.
type Lines = Vec<Vec<(f64, f64)>>;

/// A picture's tones at the size it's sewn and, with its background
/// gone, which of it is its subject.
struct Toned {
    tone: Tone,
    mask: Option<Mask>,
}

/// A picture decoded, as its rows read it: what a photo is sewn from, at
/// whatever size and with whatever settings, without decoding it again.
pub struct Picture {
    /// The image's width and height, pixels.
    size: (u32, u32),
    grid: Grid,
    /// Its tones at the sizes it was last sewn, the latest last: what a
    /// change of angle or contrast is sewn from.
    toned: Mutex<Vec<([u64; 4], Arc<Toned>)>>,
}

impl Picture {
    /// A decoded image as rows read it.
    pub fn of(img: &Image) -> Picture {
        Picture { size: img.size(), grid: Grid::of(img), toned: Mutex::new(Vec::new()) }
    }

    /// The picture at an embedded image's address (`data:image/…;base64,`).
    fn decode(source: &str) -> Result<Picture> {
        use base64::Engine;
        let data = crate::document::references::embedded_raster_data(source)
            .ok_or_else(|| anyhow!(say!(PHOTO_KEPT)))?;
        // (Broken into lines, as Inkscape writes it.)
        let bytes = if data.bytes().any(|b| b.is_ascii_whitespace()) {
            let packed: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(packed)
        } else {
            base64::engine::general_purpose::STANDARD.decode(data)
        }
        .map_err(|e| anyhow!(say!(PHOTO_UNREAD, error = e)))?;
        #[cfg(test)]
        DECODED.with(|d| d.set(d.get() + 1));
        Ok(Picture::of(&Image::decode(&bytes).map_err(|e| anyhow!(say!(PHOTO_UNREAD, error = e)))?))
    }

    /// How tall it is for its width.
    pub fn aspect(&self) -> f64 {
        f64::from(self.size.1.max(1)) / f64::from(self.size.0.max(1))
    }

    /// Its darkness sewn `size_mm` (across, down), averaged over cells
    /// about `cell_mm` across (never finer than it's kept) and stretched
    /// so its lightest is 0 and its darkest 1; see-through is white. With
    /// a `tolerance` its background is left out (see
    /// [`FlashOptions::remove_background`]): its subject's lightest is 0
    /// and darkest 1, whatever the background was.
    fn tones(&self, size_mm: (f64, f64), cell_mm: f64, tolerance: Option<f64>) -> Toned {
        let cells = |mm: f64, most: usize| ((mm / cell_mm).ceil() as usize).clamp(2, most.max(2));
        let g = self.grid.reduced(cells(size_mm.0, self.grid.w), cells(size_mm.1, self.grid.h));
        let Some(tolerance) = tolerance else {
            return Toned { tone: g.tone(None, size_mm), mask: None };
        };
        let (keep, _) = g.subject(tolerance);
        let mut tone = g.tone(Some(&keep), size_mm);
        // The subject's tones go on a little way into the background, so
        // a row's end is the subject's tone and not half the background's.
        let (w, h) = (g.w, g.h);
        let mut known = keep.clone();
        for _ in 0..3 {
            let was = known.clone();
            for y in 0..h {
                for x in 0..w {
                    if was[y * w + x] {
                        continue;
                    }
                    let (mut sum, mut n) = (0f32, 0);
                    for yy in y.saturating_sub(1)..(y + 2).min(h) {
                        for xx in x.saturating_sub(1)..(x + 2).min(w) {
                            if was[yy * w + xx] {
                                sum += tone.v[yy * w + xx];
                                n += 1;
                            }
                        }
                    }
                    if n > 0 {
                        tone.v[y * w + x] = sum / n as f32;
                        known[y * w + x] = true;
                    }
                }
            }
        }
        let mask = Mask { w, h, keep, width_mm: size_mm.0, height_mm: size_mm.1 };
        Toned { tone, mask: Some(mask) }
    }

    /// [`Picture::tones`], kept from the last time they were asked for.
    fn toned(&self, size_mm: (f64, f64), cell_mm: f64, tolerance: Option<f64>) -> Arc<Toned> {
        let key = [size_mm.0, size_mm.1, cell_mm, tolerance.unwrap_or(f64::NAN)].map(f64::to_bits);
        {
            let mut kept = self.toned.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = kept.iter().position(|(k, _)| *k == key) {
                let toned = kept.remove(i).1;
                kept.push((key, toned.clone()));
                return toned;
            }
        }
        // Compute tones outside the lock so sibling photos at different sizes
        // can segment in parallel.
        let made = Arc::new(self.tones(size_mm, cell_mm, tolerance));
        let mut kept = self.toned.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = kept.iter().position(|(k, _)| *k == key) {
            let toned = kept.remove(i).1;
            kept.push((key, toned.clone()));
            return toned;
        }
        if kept.len() >= TONES {
            kept.remove(0);
        }
        kept.push((key, made.clone()));
        made
    }

    /// The picture sewn `size_mm` (across, down) as Flash rows: each line
    /// of sewing's needle points (mm from its top left), and how many
    /// rows they make. Only what's `inside` is sewn, where that's said.
    fn lines(
        &self,
        size_mm: (f64, f64),
        o: &FlashOptions,
        inside: Option<&dyn Fn(f64, f64) -> bool>,
    ) -> Result<(Lines, usize)> {
        if !(size_mm.0.is_finite()
            && size_mm.1.is_finite()
            && size_mm.0.min(size_mm.1) >= 5.0
            && size_mm.0.max(size_mm.1) <= 1000.0)
        {
            bail!(say!(PHOTO_SIZE));
        }
        let spacing = o.spacing_mm.clamp(*SPACING_MM.start(), *SPACING_MM.end());
        let toned = self.toned(size_mm, spacing / 2.0, o.remove_background.then_some(o.background_tolerance));
        let (lines, rows) = match (&toned.mask, inside) {
            (None, None) => {
                let (points, rows) = flash_points_capped(&toned.tone, o, MAX_STITCHES)?;
                (vec![points], rows)
            }
            (mask, inside) => {
                let keep = |x: f64, y: f64| mask.as_ref().is_none_or(|m| m.at(x, y)) && inside.is_none_or(|f| f(x, y));
                let (lines, rows) = flash_where_capped(&toned.tone, &keep, o, MAX_STITCHES)?;
                if lines.is_empty() {
                    if toned.mask.is_some() {
                        bail!(say!(PHOTO_BACKGROUND));
                    }
                    bail!(say!(PHOTO_LITTLE));
                }
                (lines, rows)
            }
        };
        let count: usize = lines.iter().map(Vec::len).sum();
        if count > MAX_STITCHES {
            bail!(say!(PHOTO_STITCHES, count = count));
        }
        Ok((lines, rows))
    }
}

#[cfg(test)]
thread_local! {
    /// How many pictures this thread has decoded.
    static DECODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The picture a photo keeps in its design (see
/// [`crate::document::references`]), decoded: once for each image, however
/// often its photo is planned. (The last few asked for are kept, and one
/// that couldn't be read is known not to read.)
pub fn picture(source: &ReferenceSource) -> Result<Arc<Picture>> {
    /// Each by its image's key, the latest asked for last.
    type Kept = Vec<(String, Result<Arc<Picture>, String>)>;
    static KEPT: Mutex<Kept> = Mutex::new(Vec::new());
    {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = kept.iter().position(|(k, _)| k == source.key()) {
            let made = kept.remove(i).1;
            kept.push((source.key().to_string(), made.clone()));
            return made.map_err(|e| anyhow!(e));
        }
    }
    // Decode outside the global lock so multi-photo plans decode in parallel.
    let made = Picture::decode(&source.source).map(Arc::new).map_err(|e| e.to_string());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = kept.iter().position(|(k, _)| k == source.key()) {
        let existing = kept.remove(i).1;
        kept.push((source.key().to_string(), existing.clone()));
        return existing.map_err(|e| anyhow!(e));
    }
    if kept.len() >= PICTURES {
        drop(kept.remove(0));
    }
    kept.push((source.key().to_string(), made.clone()));
    made.map_err(|e| anyhow!(e))
}

/// Where a photo's picture lies over its frame (hoop units): for sewing it,
/// and for showing it as it will be sewn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// The picture's top left corner.
    pub corner: P,
    /// Its top edge, and its left one, from that corner.
    pub top: P,
    pub left: P,
    /// The frame is the picture's four corners: all of it is the photo.
    /// Otherwise only what of it is inside the outline is.
    pub whole: bool,
}

impl Placed {
    /// A picture `aspect` times as tall as it's wide, over the outline
    /// `rings` (see [`sew_frame`]). None for an outline with no points.
    pub fn over(rings: &[Polyline], aspect: f64) -> Option<Placed> {
        if let [r] = rings
            && r.len() == 4
            && (r[0] + r[2]).dist(r[1] + r[3]) < 0.5
        {
            return Some(Placed { corner: r[0], top: r[1] - r[0], left: r[3] - r[0], whole: true });
        }
        let mut b = crate::geom::Bounds::empty();
        rings.iter().flatten().for_each(|&p| b.add(p));
        if b.is_empty() {
            return None;
        }
        let (bw, bh) = (b.max.x - b.min.x, b.max.y - b.min.y);
        let w = bw.max(bh / aspect);
        let h = w * aspect;
        let corner = P::new((b.min.x + b.max.x - w) / 2.0, (b.min.y + b.max.y - h) / 2.0);
        Some(Placed { corner, top: P::new(w, 0.0), left: P::new(0.0, h), whole: false })
    }

    /// Where in the picture a point is: across it and down it, 0 to 1
    /// within it.
    pub fn within(&self, p: P) -> (f64, f64) {
        let cross = |a: P, b: P| a.x * b.y - a.y * b.x;
        let (d, area) = (p - self.corner, cross(self.top, self.left));
        if area == 0.0 {
            return (0.0, 0.0);
        }
        (cross(d, self.left) / area, cross(self.top, d) / area)
    }
}

/// A photo object's stitches: `picture` sewn as Flash rows over its frame,
/// each line of sewing's needle points (hoop units).
///
/// The frame is the object's outline, `rings`: four corners from the
/// picture's top left, clockwise, as a photo is brought in, and however
/// it's been moved, turned, stretched or flipped since. The rows are sewn
/// anew at the size it is now (`o`'s width is the frame's), their angle
/// from the frame's top edge. An outline that's been made some other
/// shape has the picture upright over the whole of it, at the picture's
/// own proportions, and sews what's inside it.
pub fn sew_frame(picture: &Picture, rings: &[Polyline], rule: FillRule, o: &FlashOptions) -> Result<Vec<Polyline>> {
    let Some(Placed { corner, top, left, whole }) = Placed::over(rings, picture.aspect()) else {
        bail!(say!(PHOTO_FRAME));
    };
    let size_mm = (top.len() / 10.0, left.len() / 10.0);
    let area = (top.x * left.y - top.y * left.x).abs();
    let min_altitude_mm = area / top.len().max(left.len()).max(1e-9) / 10.0;
    if !(size_mm.0.is_finite()
        && size_mm.1.is_finite()
        && size_mm.0.min(size_mm.1) >= 5.0
        && size_mm.0.max(size_mm.1) <= 1000.0
        && min_altitude_mm >= 5.0)
    {
        bail!(say!(PHOTO_SIZE));
    }
    let place = |x: f64, y: f64| corner + top * (x / size_mm.0) + left * (y / size_mm.1);
    let outline = (!whole).then(|| Banded::new(rings, rule));
    let inside = |x: f64, y: f64| outline.as_ref().is_some_and(|b| b.inside(place(x, y)));
    let (lines, _) = picture.lines(size_mm, o, outline.is_some().then_some(&inside as &dyn Fn(f64, f64) -> bool))?;
    // Needle points sit on whole 0.1 mm units.
    let mut runs: Vec<Polyline> = Vec::with_capacity(lines.len());
    for line in lines {
        let mut run: Polyline = Vec::with_capacity(line.len());
        for (x, y) in line {
            let q = place(x, y);
            let p = P::new(q.x.round(), q.y.round());
            if run.last() != Some(&p) {
                run.push(p);
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
    }
    Ok(runs)
}

/// Which of the picture is its subject, to sew, and which its background,
/// left bare: on the same grid as its [`Tone`].
#[derive(Clone, Debug)]
pub struct Mask {
    w: usize,
    h: usize,
    keep: Vec<bool>,
    width_mm: f64,
    height_mm: f64,
}

impl Mask {
    /// A mask of its own values, row by row (for tests and drawings).
    pub fn from_values(w: usize, h: usize, keep: Vec<bool>, width_mm: f64) -> Mask {
        assert_eq!(keep.len(), w * h);
        Mask { w, h, keep, width_mm, height_mm: width_mm * h as f64 / w as f64 }
    }

    /// Whether a point of the sewn picture (mm from its top left) is its
    /// subject's.
    pub fn at(&self, x: f64, y: f64) -> bool {
        let gx = ((x / self.width_mm * self.w as f64) as usize).min(self.w - 1);
        let gy = ((y / self.height_mm * self.h as f64) as usize).min(self.h - 1);
        self.keep[gy * self.w + gx]
    }

    /// How much of the picture is its subject, 0 to 1.
    pub fn share(&self) -> f64 {
        self.keep.iter().filter(|&&k| k).count() as f64 / self.keep.len() as f64
    }
}

/// How much of what a row can cover its thread should (0: the least, a
/// running stitch; 1: all of it) where the picture is `dark` (0 to 1).
fn cover(dark: f64, o: &FlashOptions) -> f64 {
    // Contrast, about the middle.
    let k = if o.contrast >= 0.0 { 1.0 + o.contrast / 50.0 } else { 1.0 + o.contrast / 125.0 };
    let dark = ((0.5 + (dark - 0.5) * k) / SOLID_FROM).clamp(0.0, 1.0);
    let d = if o.dark_fabric { 1.0 - dark } else { dark };
    // The light the cloth should still show is the photo's, as the eye
    // has it (`gamma` of 1) or as it's reflected (2.2).
    1.0 - (1.0 - d).powf(o.gamma.clamp(0.5, 3.0))
}

/// How a row is sewn where it should `cover` (see [`cover`]): how far the
/// needle swings across the row, and how far along it each stitch goes.
fn stitch(cover: f64, spacing: f64, o: &FlashOptions) -> (f64, f64) {
    let thread = o.thread_mm.clamp(0.1, spacing / 2.0);
    let close = o.density_mm.clamp(0.25, 1.5) / 2.0;
    let run = o.run_mm.clamp(1.0, 6.0);
    let least = o.min_width_mm.clamp(0.2, spacing - thread);
    // A running stitch hides a thread's breadth of its row already: that
    // is the photo's white. Its black is rows that touch.
    let hidden = thread + (spacing - thread) * cover.clamp(0.0, 1.0);
    let satin = hidden - thread + PULL_MM;
    if satin >= least {
        return (satin.min(spacing), close);
    }
    // Too narrow for a satin: a zigzag of the least width, its stitches
    // as far apart as lays that much thread (`per` mm of it a mm of row).
    let per = hidden / thread;
    let step = least / (per * per - 1.0).max(1e-9).sqrt();
    if step.hypot(least) >= run { (0.0, run) } else { (least, step.max(close)) }
}

/// The rows a picture is sewn in: where they run, and how each is sewn.
struct Rows<'a> {
    tone: &'a Tone,
    o: &'a FlashOptions,
    spacing: f64,
    close: f64,
    run: f64,
    /// Along the rows, and across them.
    d: (f64, f64),
    n: (f64, f64),
}

impl<'a> Rows<'a> {
    fn new(tone: &'a Tone, o: &'a FlashOptions) -> Rows<'a> {
        let th = o.angle.to_radians();
        Rows {
            tone,
            o,
            spacing: o.spacing_mm.clamp(*SPACING_MM.start(), *SPACING_MM.end()),
            close: o.density_mm.clamp(0.25, 1.5) / 2.0,
            run: o.run_mm.clamp(1.0, 6.0),
            d: (th.cos(), th.sin()),
            n: (-th.sin(), th.cos()),
        }
    }

    /// The point `u` along the row that's `v` across (kept inside the
    /// picture to the last decimal).
    fn at(&self, v: f64, u: f64) -> (f64, f64) {
        (
            (v * self.n.0 + u * self.d.0).clamp(0.0, self.tone.width_mm),
            (v * self.n.1 + u * self.d.1).clamp(0.0, self.tone.height_mm),
        )
    }

    /// Each row's line: how far across it is, and from where to where
    /// along it is inside the picture.
    fn lines(&self) -> Vec<(f64, f64, f64)> {
        let (w, h) = (self.tone.width_mm, self.tone.height_mm);
        let (d, n) = (self.d, self.n);
        // The rows, across the way they run: from the corner furthest back.
        let across = |x: f64, y: f64| x * n.0 + y * n.1;
        let corners = [across(0.0, 0.0), across(w, 0.0), across(0.0, h), across(w, h)];
        let (v0, v1) = (
            corners.iter().copied().fold(f64::INFINITY, f64::min),
            corners.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        let count = ((v1 - v0) / self.spacing).floor().max(1.0) as usize;
        // (Whole rows, the leftover shared between the two sides.)
        let first = v0 + ((v1 - v0) - count as f64 * self.spacing) / 2.0 + self.spacing / 2.0;
        let mut lines = Vec::with_capacity(count);
        for k in 0..count {
            let v = first + k as f64 * self.spacing;
            let (mut u0, mut u1) = (f64::NEG_INFINITY, f64::INFINITY);
            let mut inside = true;
            for (base, dir, most) in [(v * n.0, d.0, w), (v * n.1, d.1, h)] {
                if dir.abs() < 1e-9 {
                    inside &= (0.0..=most).contains(&base);
                } else {
                    let (a, b) = ((0.0 - base) / dir, (most - base) / dir);
                    u0 = u0.max(a.min(b));
                    u1 = u1.min(a.max(b));
                }
            }
            if inside && u1 - u0 >= 1.0 {
                lines.push((v, u0, u1));
            }
        }
        lines
    }

    /// The row `v` across, sewn from `u0` to `u1` along it.
    fn sew(&self, v: f64, u0: f64, u1: f64) -> Vec<(f64, f64)> {
        let (w, h) = (self.tone.width_mm, self.tone.height_mm);
        let mut row: Vec<(f64, f64)> = vec![self.at(v, u0)];
        let sewn = |u: f64| {
            let c = self.at(v, u);
            (c, stitch(cover(self.tone.at(c.0, c.1), self.o), self.spacing, self.o))
        };
        // Along the row a little at a time, a stitch wherever a stitch's
        // worth of it has gone by: each as long as the photo there asks.
        let mut side = 1.0;
        let mut due = 0.0;
        let mut u = u0;
        while u + FINE < u1 {
            let (_, (_, step)) = sewn(u + FINE / 2.0);
            let gone = FINE / step;
            if due + gone >= 1.0 {
                let here = u + FINE * (1.0 - due) / gone;
                // (Not a sliver of a stitch before the row's end.)
                if u1 - here < self.close {
                    break;
                }
                let (c, (swing, _)) = sewn(here);
                let off = side * swing / 2.0;
                row.push(((c.0 + off * self.n.0).clamp(0.0, w), (c.1 + off * self.n.1).clamp(0.0, h)));
                if swing > 0.0 {
                    side = -side;
                }
                due += gone - 1.0;
            } else {
                due += gone;
            }
            u += FINE;
        }
        row.push(self.at(v, u1));
        row
    }

    /// Running stitches from `from` to `to`, added to `out` (`from`
    /// itself isn't).
    fn link(&self, from: (f64, f64), to: (f64, f64), out: &mut Vec<(f64, f64)>) {
        let far = (to.0 - from.0).hypot(to.1 - from.1);
        if far < 1e-6 {
            return;
        }
        let parts = (far / self.run).ceil().max(1.0) as usize;
        for i in 1..=parts {
            let t = i as f64 / parts as f64;
            out.push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        }
    }
}

/// The picture's needle points in sewing order (mm from its top left),
/// and how many rows they make.
pub fn flash_points(tone: &Tone, o: &FlashOptions) -> (Vec<(f64, f64)>, usize) {
    flash_points_capped(tone, o, usize::MAX).expect("uncapped flash_points")
}

fn flash_points_capped(tone: &Tone, o: &FlashOptions, max_stitches: usize) -> Result<(Vec<(f64, f64)>, usize)> {
    let r = Rows::new(tone, o);
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut rows = 0;
    for (v, u0, u1) in r.lines() {
        let mut row = r.sew(v, u0, u1);
        if rows % 2 == 1 {
            row.reverse();
        }
        // Along the picture's edge from the row before to this one.
        if let (Some(&from), Some(&to)) = (out.last(), row.first()) {
            let mut last = from;
            for p in edge_path(from, to, tone.width_mm, tone.height_mm).into_iter().chain([to]) {
                r.link(last, p, &mut out);
                last = p;
            }
            out.extend(row.into_iter().skip(1));
        } else {
            out.extend(row);
        }
        if out.len() > max_stitches {
            bail!(say!(PHOTO_STITCHES_OVER, most = max_stitches));
        }
        rows += 1;
    }
    Ok((out, rows))
}

/// [`flash_points`] of the picture's subject alone (what `mask` keeps),
/// its background left bare: a line of sewing for each piece of it rows
/// can sew without crossing the background, the thread cut between them,
/// and how many rows they make.
///
/// A row goes only as far as the subject does. From one to the next the
/// thread runs along a row's own line (under the stitches about to be
/// sewn, or over those just sewn), never over bare cloth.
pub fn flash_subject(tone: &Tone, mask: &Mask, o: &FlashOptions) -> (Vec<Vec<(f64, f64)>>, usize) {
    flash_where_capped(tone, &|x, y| mask.at(x, y), o, usize::MAX).expect("uncapped flash_subject")
}

/// [`flash_subject`], its subject wherever `keep` says (of a point of the
/// sewn picture, mm from its top left).
fn flash_where_capped(
    tone: &Tone,
    keep: &dyn Fn(f64, f64) -> bool,
    o: &FlashOptions,
    max_stitches: usize,
) -> Result<(Lines, usize)> {
    let r = Rows::new(tone, o);
    let lines = r.lines();
    // Each piece: the stretches of rows that follow one another, one a row.
    let mut pieces: Vec<Vec<(usize, f64, f64)>> = Vec::new();
    let mut before: Vec<(usize, f64, f64)> = Vec::new();
    let mut rows = 0;
    let over = |a: (f64, f64), b: (f64, f64)| a.0.max(b.0) + 0.5 < a.1.min(b.1);
    for (k, &(v, u0, u1)) in lines.iter().enumerate() {
        // Where the row is on the subject.
        let mut on: Vec<(f64, f64)> = Vec::new();
        let mut u = u0;
        while u < u1 {
            let p = r.at(v, (u + FINE / 2.0).min(u1));
            if keep(p.0, p.1) {
                match on.last_mut() {
                    Some(last) if u - last.1 < GAP_MM => last.1 = (u + FINE).min(u1),
                    _ => on.push((u, (u + FINE).min(u1))),
                }
            }
            u += FINE;
        }
        on.retain(|s| s.1 - s.0 >= BIT_MM);
        rows += usize::from(!on.is_empty());
        // A stretch goes on with the piece above it. Where two are under
        // one, or one under two, the pair that share the most row go on
        // together and the other starts, or ends, a piece.
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for (i, &s) in on.iter().enumerate() {
            for (j, b) in before.iter().enumerate() {
                if over(s, (b.1, b.2)) {
                    pairs.push((s.1.min(b.2) - s.0.max(b.1), i, j));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut goes: Vec<Option<usize>> = vec![None; on.len()];
        let mut taken = vec![false; before.len()];
        for (_, i, j) in pairs {
            if goes[i].is_none() && !taken[j] {
                goes[i] = Some(before[j].0);
                taken[j] = true;
            }
        }
        let mut now = Vec::with_capacity(on.len());
        for (&s, piece) in on.iter().zip(goes) {
            let piece = piece.unwrap_or_else(|| {
                pieces.push(Vec::new());
                pieces.len() - 1
            });
            pieces[piece].push((k, s.0, s.1));
            now.push((piece, s.0, s.1));
        }
        before = now;
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    for piece in pieces {
        if piece.iter().map(|s| s.2 - s.1).sum::<f64>() < PIECE_MM {
            continue;
        }
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for (j, &(k, a, b)) in piece.iter().enumerate() {
            let v = lines[k].0;
            let forward = j % 2 == 0;
            let mut row = r.sew(v, a, b);
            if !forward {
                row.reverse();
            }
            if let Some(&last) = pts.last() {
                // From the end of the row before (`e` along) to the start
                // of this one (`s` along): across to this row where it
                // reaches further than that one did and then out along
                // it, else back along that one and then across.
                let (kb, ab, bb) = piece[j - 1];
                let (e, s) = if forward { (ab, a) } else { (bb, b) };
                let further = if forward { s < e } else { s > e };
                let corner = if further { r.at(v, e) } else { r.at(lines[kb].0, s) };
                r.link(last, corner, &mut pts);
                r.link(corner, row[0], &mut pts);
                pts.extend(row.into_iter().skip(1));
            } else {
                pts.extend(row);
            }
            if total + pts.len() > max_stitches {
                bail!(say!(PHOTO_STITCHES_OVER, most = max_stitches));
            }
        }
        total += pts.len();
        out.push(pts);
    }
    Ok((out, rows))
}

/// The corners passed going round the edge of a `w` by `h` picture from
/// `a` to `b` (both on its edge), the shorter way.
fn edge_path(a: (f64, f64), b: (f64, f64), w: f64, h: f64) -> Vec<(f64, f64)> {
    let around = 2.0 * (w + h);
    // How far round from the top left corner, clockwise.
    let along = |p: (f64, f64)| {
        let e = 1e-6;
        if p.1 <= e {
            p.0
        } else if p.0 >= w - e {
            w + p.1
        } else if p.1 >= h - e {
            w + h + (w - p.0)
        } else {
            2.0 * w + h + (h - p.1)
        }
    };
    let corner = [(0.0, (0.0, 0.0)), (w, (w, 0.0)), (w + h, (w, h)), (2.0 * w + h, (0.0, h))];
    let (ta, tb) = (along(a), along(b));
    let forward = (tb - ta).rem_euclid(around);
    let clockwise = forward <= around - forward;
    let far = if clockwise { forward } else { around - forward };
    let mut on: Vec<(f64, (f64, f64))> = corner
        .iter()
        .filter_map(|&(t, p)| {
            let gone = if clockwise { (t - ta).rem_euclid(around) } else { (ta - t).rem_euclid(around) };
            (gone > 1e-6 && gone < far - 1e-6).then_some((gone, p))
        })
        .collect();
    on.sort_by(|x, y| x.0.total_cmp(&y.0));
    on.into_iter().map(|(_, p)| p).collect()
}

/// Sew `picture` as Flash rows without serializing to SVG: for live preview
/// (reuses `picture`'s decoded grid and tone cache across option tweaks).
pub fn flash_preview(picture: &Picture, o: &FlashOptions) -> Result<(Photo, Vec<Vec<P>>)> {
    if !(o.width_mm.is_finite() && (5.0..=1000.0).contains(&o.width_mm)) {
        bail!("a photo is sewn 5 to 1000 mm wide");
    }
    let size_mm = (o.width_mm, o.width_mm * picture.aspect());
    let (lines, rows) = picture.lines(size_mm, o, None)?;
    // Needle points sit on whole 0.1 mm units.
    let mut runs: Vec<Vec<P>> = Vec::with_capacity(lines.len());
    for line in lines {
        let mut run: Vec<P> = Vec::with_capacity(line.len());
        for (x, y) in line {
            let p = P::new((x * 10.0).round(), (y * 10.0).round());
            if run.last() != Some(&p) {
                run.push(p);
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
    }
    let stitches = runs.iter().map(Vec::len).sum();
    let trims = runs.len().saturating_sub(1);
    let photo = Photo {
        svg: String::new(),
        thread: o.thread,
        stitches,
        rows,
        trims,
        width_mm: size_mm.0,
        height_mm: size_mm.1,
    };
    Ok((photo, runs))
}

/// Sew `img` as Flash rows.
pub fn flash(img: &Image, o: &FlashOptions) -> Result<Photo> {
    let picture = Picture::of(img);
    let (mut photo, runs) = flash_preview(&picture, o)?;
    let cut = (0..runs.len()).map(|i| i > 0).collect();
    let file = StitchFile {
        name: String::new(),
        blocks: vec![StitchBlock {
            color: o.thread,
            runs,
            trims: cut,
            given: true,
            thread: None,
            vp3: None,
        }],
        ..StitchFile::default()
    };
    photo.svg = crate::formats::read::to_svg(&file);
    Ok(photo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_suggestion_needs_a_distinct_subject() {
        let suggest = |pixel: fn(u32, u32) -> [u8; 4]| {
            let bytes = vectorcraft_trace::Raster::from_fn(64, 64, pixel).encode_png();
            suggest_remove_background(&Image::decode(&bytes).unwrap())
        };
        const INK: [u8; 4] = [20, 45, 60, 255];
        const PAPER: [u8; 4] = [210, 195, 175, 255];
        fn subject(x: u32, y: u32) -> bool {
            (16..48).contains(&x) && (14..50).contains(&y)
        }
        fn islands(x: u32, y: u32) -> bool {
            (3..7).contains(&(x % 10)) && (3..7).contains(&(y % 10))
        }
        assert!(suggest(|x, y| if subject(x, y) || islands(x, y) { INK } else { PAPER }));
        assert!(suggest(|x, y| if subject(x, y) { INK } else { [0; 4] }));
        assert!(!suggest(|x, y| if islands(x, y) { INK } else { PAPER }));
        assert!(!suggest(|_, _| PAPER));
        assert!(!suggest(|_, _| [0; 4]));
        assert!(!suggest(|x, _| if x < 32 { INK } else { PAPER }));
        assert!(!suggest(|x, _| [x as u8 * 4, 0, 0, 255]));
    }

    /// Dark on the left, light on the right, 40 by 20 mm.
    fn ramp() -> Tone {
        let (w, h) = (40, 20);
        let v = (0..w * h).map(|i| 1.0 - (i % w) as f32 / (w - 1) as f32).collect();
        Tone::from_values(w, h, v, 40.0)
    }

    /// One tone all over, 40 by 20 mm.
    fn flat(dark: f32) -> Tone {
        Tone::from_values(4, 2, vec![dark; 8], 40.0)
    }

    /// How far the needle swings across its row, and how far along it a
    /// stitch goes, on average over the stitches wholly between `from`
    /// and `to` mm across the picture.
    fn sewing(pts: &[(f64, f64)], from: f64, to: f64) -> (f64, f64) {
        let inside: Vec<_> = pts.windows(2).filter(|s| s.iter().all(|p| p.0 > from && p.0 < to)).collect();
        let mean = |f: fn(&[(f64, f64)]) -> f64| inside.iter().map(|s| f(s)).sum::<f64>() / inside.len() as f64;
        (mean(|s| (s[1].1 - s[0].1).abs()), mean(|s| (s[1].0 - s[0].0).abs()))
    }

    /// How much of the cloth a thread `thread` mm wide hides in each of
    /// `bands` equal bands across the middle of a 40 by 20 mm picture
    /// (2 mm in from its sides, where the rows turn).
    fn hidden(pts: &[(f64, f64)], thread: f64, bands: usize) -> Vec<f64> {
        const PX: f64 = 0.05;
        let (cols, rows) = ((40.0 / PX) as usize, (20.0 / PX) as usize);
        let mut ink = vec![false; cols * rows];
        let r = thread / 2.0;
        for s in pts.windows(2) {
            let far = (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
            let n = (far / (PX / 2.0)).ceil().max(1.0) as usize;
            for i in 0..=n {
                let t = i as f64 / n as f64;
                let (x, y) = (s[0].0 + (s[1].0 - s[0].0) * t, s[0].1 + (s[1].1 - s[0].1) * t);
                let (x0, x1) = (((x - r) / PX).floor().max(0.0) as usize, (((x + r) / PX).ceil() as usize).min(cols));
                let (y0, y1) = (((y - r) / PX).floor().max(0.0) as usize, (((y + r) / PX).ceil() as usize).min(rows));
                for py in y0..y1 {
                    for px in x0..x1 {
                        let (dx, dy) = ((px as f64 + 0.5) * PX - x, (py as f64 + 0.5) * PX - y);
                        if dx * dx + dy * dy <= r * r {
                            ink[py * cols + px] = true;
                        }
                    }
                }
            }
        }
        // (Whole rows only: 12 of them, 1.6 mm apart, in the 20 mm.)
        let (top, bottom) = ((0.4 / PX) as usize, (19.6 / PX) as usize);
        (0..bands)
            .map(|b| {
                let x0 = ((2.0 + 36.0 * b as f64 / bands as f64) / PX) as usize;
                let x1 = ((2.0 + 36.0 * (b + 1) as f64 / bands as f64) / PX) as usize;
                let on = (top..bottom).map(|y| ink[y * cols + x0..y * cols + x1].iter().filter(|&&i| i).count()).sum::<usize>();
                on as f64 / ((bottom - top) * (x1 - x0)) as f64
            })
            .collect()
    }

    #[test]
    fn a_row_is_a_satin_where_the_photo_is_dark_and_a_running_stitch_where_its_white() {
        let o = FlashOptions::default();
        let (pts, rows) = flash_points(&flat(1.0), &o);
        assert_eq!(rows, 12, "20 mm of rows 1.6 mm apart");
        let (swing, along) = sewing(&pts, 2.0, 38.0);
        assert!((1.35..=1.45).contains(&swing), "nearly the rows' distance apart: {swing}");
        assert!((0.2..=0.25).contains(&along), "a satin's stitches: {along}");

        let (pts, _) = flash_points(&flat(0.0), &o);
        let (swing, along) = sewing(&pts, 2.0, 38.0);
        assert!(swing < 0.01, "straight along the row: {swing}");
        assert!((2.3..=2.51).contains(&along), "a running stitch's length: {along}");
    }

    #[test]
    fn between_a_satin_and_a_running_stitch_the_zigzag_opens_up() {
        // (A satin is never narrower than half a millimetre: a lighter
        // tone is the same zigzag with its stitches further apart.)
        let o = FlashOptions::default();
        let mut before = 0.0;
        for dark in [0.25, 0.15, 0.08, 0.03] {
            let (pts, _) = flash_points(&flat(dark), &o);
            let (swing, along) = sewing(&pts, 2.0, 38.0);
            assert!((0.45..=0.55).contains(&swing), "{dark}: {swing}");
            assert!(along > before + 0.05, "{dark}: {along} after {before}");
            before = along;
        }
        assert!(before < 2.5);
    }

    #[test]
    fn thread_hides_the_cloth_as_the_photo_is_dark() {
        // Sewn, then drawn as thread and measured: from a running
        // stitch's worth of the row at white (a thread's width in the
        // rows' distance) to all of it at black, evenly in between.
        let o = FlashOptions::default();
        let (pts, _) = flash_points(&ramp(), &o);
        let got = hidden(&pts, o.thread_mm, 12);
        let least = o.thread_mm / o.spacing_mm;
        for (b, &g) in got.iter().enumerate() {
            // (The band's middle; the ramp is dark on the left.)
            let dark = 1.0 - (2.0 + 36.0 * (b as f64 + 0.5) / 12.0) / 40.0;
            let want = least + (1.0 - least) * (dark / SOLID_FROM).min(1.0);
            assert!((g - want).abs() < 0.08, "band {b}: hides {g:.2} of the cloth, for {want:.2} ({got:.2?})");
        }
        assert!(got.windows(2).all(|w| w[1] < w[0] + 0.01), "lighter all the way: {got:.2?}");
    }

    #[test]
    fn the_rows_are_one_line_joined_along_the_edge() {
        for angle in [0.0, 30.0, 45.0, 90.0, -60.0] {
            let o = FlashOptions { angle, ..FlashOptions::default() };
            let (pts, rows) = flash_points(&ramp(), &o);
            assert!(rows > 5, "{angle}: {rows}");
            for s in pts.windows(2) {
                let far = (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
                assert!(far <= 2.56, "{angle}: a stitch of {far} mm from {:?}", s[0]);
            }
            for p in &pts {
                assert!((0.0..=40.0).contains(&p.0) && (0.0..=20.0).contains(&p.1), "{angle}: {p:?}");
            }
        }
    }

    #[test]
    fn on_dark_cloth_the_thread_is_the_photos_light() {
        let o = FlashOptions { dark_fabric: true, ..FlashOptions::default() };
        let (white, _) = flash_points(&flat(0.0), &o);
        let (black, _) = flash_points(&flat(1.0), &o);
        assert!(sewing(&white, 2.0, 38.0).0 > 1.35 && sewing(&black, 2.0, 38.0).0 < 0.01);
        // A background that's nearly black is bare too: straight rows,
        // not rippled by what little light it has.
        let (nearly, _) = flash_points(&flat(0.93), &o);
        let (swing, along) = sewing(&nearly, 2.0, 38.0);
        assert!(swing < 0.01 && along > 2.3, "{swing} {along}");
    }

    /// A 40 by 20 mm picture's subject: what's within `r` mm of any of
    /// `middles`.
    fn discs(middles: &[(f64, f64)], r: f64) -> Mask {
        let (w, h) = (80, 40);
        let keep = (0..w * h)
            .map(|i| {
                let (x, y) = (((i % w) as f64 + 0.5) / 2.0, ((i / w) as f64 + 0.5) / 2.0);
                middles.iter().any(|m| (x - m.0).hypot(y - m.1) <= r)
            })
            .collect();
        Mask::from_values(w, h, keep, 40.0)
    }

    #[test]
    fn with_the_background_gone_the_rows_sew_the_subject_alone() {
        let o = FlashOptions::default();
        for angle in [0.0, 30.0, 90.0] {
            let o = FlashOptions { angle, ..o.clone() };
            let (lines, rows) = flash_subject(&flat(0.6), &discs(&[(20.0, 10.0)], 8.0), &o);
            assert_eq!(lines.len(), 1, "{angle}: one piece, one line of sewing");
            assert!((8..=11).contains(&rows), "{angle}: 16 mm of rows 1.6 mm apart: {rows}");
            let pts = &lines[0];
            // On the disc (to within a cell of its edge and half a row's
            // breadth), right across it, and no stitch over bare cloth.
            for p in pts {
                let from = (p.0 - 20.0).hypot(p.1 - 10.0);
                assert!(from < 8.0 + 0.5 + 0.8, "{angle}: {p:?} is {from} mm from the middle");
            }
            let wide = pts.iter().map(|p| p.0).fold(0.0, f64::max) - pts.iter().map(|p| p.0).fold(40.0, f64::min);
            assert!(wide > 14.0, "{angle}: {wide}");
            for s in pts.windows(2) {
                let far = (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
                assert!(far <= 2.56, "{angle}: a stitch of {far} mm from {:?}", s[0]);
            }
        }
    }

    #[test]
    fn each_piece_of_the_subject_is_a_line_of_its_own() {
        let o = FlashOptions::default();
        let (lines, _) = flash_subject(&flat(0.6), &discs(&[(9.0, 10.0), (31.0, 10.0)], 6.0), &o);
        assert_eq!(lines.len(), 2, "the thread is cut between them, not run across");
        assert!(lines[0].iter().all(|p| p.0 < 17.0) && lines[1].iter().all(|p| p.0 > 23.0));
        // Two that overlap, their rows apart above and below where they
        // meet: one line goes down through one and the join, and the rest
        // of the other, above and below, is a line each.
        let (lines, _) = flash_subject(&flat(0.6), &discs(&[(13.0, 10.0), (27.0, 10.0)], 8.0), &o);
        assert_eq!(lines.len(), 3);
        // A speck isn't sewn.
        let (lines, _) = flash_subject(&flat(0.6), &discs(&[(20.0, 10.0)], 1.0), &o);
        assert!(lines.is_empty());
    }

    /// A 200 by 100 image: `around` all round a disc of `middle`.
    fn portrait(around: [u8; 4], middle: [u8; 4]) -> Image {
        let png = vectorcraft_trace::Raster::from_fn(200, 100, |x, y| {
            if (x as f64 - 100.0).hypot(y as f64 - 50.0) < 35.0 { middle } else { around }
        })
        .encode_png();
        Image::decode(&png).unwrap()
    }

    #[test]
    fn the_background_is_the_plain_surround_or_whats_see_through() {
        let o = FlashOptions { width_mm: 40.0, remove_background: true, ..FlashOptions::default() };
        // A dark surround, a light one, and none at all (a cut-out).
        for around in [[20, 24, 30, 255], [235, 230, 222, 255], [0, 0, 0, 0]] {
            let img = portrait(around, [120, 110, 100, 255]);
            let mask = Picture::of(&img).tones((40.0, 20.0), 0.8, Some(o.background_tolerance)).mask.unwrap();
            assert!(mask.at(20.0, 10.0) && !mask.at(2.0, 2.0) && !mask.at(38.0, 18.0), "{around:?}");
            // (The disc is 0.19 of the picture.)
            assert!((0.17..0.23).contains(&mask.share()), "{around:?}: {}", mask.share());
            let photo = flash(&img, &o).unwrap();
            assert_eq!(photo.trims, 0, "{around:?}");
            let whole = flash(&img, &FlashOptions { remove_background: false, ..o.clone() }).unwrap();
            assert!(photo.stitches < whole.stitches, "{around:?}: {} of {}", photo.stitches, whole.stitches);
        }
        // A bit of the surround cut off from the edges by the subject isn't
        // sewn as if it were more of it: here, a far smaller disc beside it.
        let png = vectorcraft_trace::Raster::from_fn(200, 100, |x, y| {
            let from = |cx: f64, cy: f64| (x as f64 - cx).hypot(y as f64 - cy);
            if from(100.0, 50.0) < 35.0 || from(180.0, 20.0) < 7.0 { [120, 110, 100, 255] } else { [20, 24, 30, 255] }
        })
        .encode_png();
        let img = Image::decode(&png).unwrap();
        let mask = Picture::of(&img).tones((40.0, 20.0), 0.8, Some(o.background_tolerance)).mask.unwrap();
        assert!(mask.at(20.0, 10.0) && !mask.at(36.0, 4.0));
        // A photo with no surround to speak of is sewn whole.
        let img = portrait([120, 110, 100, 255], [120, 110, 100, 255]);
        let mask = Picture::of(&img).tones((40.0, 20.0), 0.8, Some(0.0)).mask.unwrap();
        assert!(mask.share() < 0.01, "all one color is all background: {}", mask.share());
        assert!(flash(&img, &o).is_err());
    }

    /// A 120 by 80 image, its left half dark and its right half light,
    /// as a design keeps it.
    fn kept() -> std::sync::Arc<str> {
        use base64::Engine;
        let png = vectorcraft_trace::Raster::from_fn(120, 80, |x, _| {
            let v = if x < 60 { 20 } else { 240 };
            [v, v, v, 255]
        })
        .encode_png();
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)).into()
    }

    /// A design with that picture as a photo, 60 by 40 mm in the middle
    /// of the hoop, its rows 1.6 mm apart.
    fn design() -> crate::document::Document {
        let mut d = crate::document::Document::empty();
        d.add_photo(kept(), (60., 40.), (0., 0.), &FlashOptions::default().params(), [0x1d, 0x22, 0x38]).unwrap();
        d
    }

    /// A design's needle points, and how many of them are left of the
    /// hoop's middle.
    fn sewn(d: &crate::document::Document) -> (Vec<P>, usize) {
        let plan = d.plan();
        assert!(plan.notes.is_empty(), "{:?}", plan.notes);
        let pts: Vec<P> = plan.shape_stitches(0).into_iter().flatten().collect();
        let left = pts.iter().filter(|p| p.x < 0.0).count();
        (pts, left)
    }

    fn bounds(pts: &[P]) -> crate::geom::Bounds {
        let mut b = crate::geom::Bounds::empty();
        pts.iter().for_each(|&p| b.add(p));
        b
    }

    #[test]
    fn a_photo_object_is_sewn_as_flash_sews_its_picture_at_its_frames_size() {
        let d = design();
        let source = d.shapes[0].photo.clone().unwrap();
        let o = FlashOptions::default();
        // Its frame as it is in the design: the lines Flash makes of the
        // picture 60 mm wide, put where the frame is.
        let crate::svg::Geometry::Fill { rings, rule } = &d.shapes[0].geometry else { panic!() };
        let lines = sew_frame(&picture(&source).unwrap(), rings, *rule, &o).unwrap();
        let (flash, _) = picture(&source).unwrap().lines((60., 40.), &o, None).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].len() > 2000 && lines[0].len() <= flash[0].len(), "{} of {}", lines[0].len(), flash[0].len());
        let at = |(x, y): (f64, f64)| P::new((x * 10.0 - 300.0).round(), (y * 10.0 - 200.0).round());
        assert_eq!((lines[0][0], *lines[0].last().unwrap()), (at(flash[0][0]), at(*flash[0].last().unwrap())));
        // Planned, that's what the design sews: in its frame, and thread
        // where the picture is dark.
        let (pts, left) = sewn(&d);
        assert!(pts.len() * 10 > lines[0].len() * 9, "{} of {}", pts.len(), lines[0].len());
        let b = bounds(&pts);
        assert!(b.min.x >= -300.0 && b.max.x <= 300.0 && b.min.y >= -200.0 && b.max.y <= 200.0, "{b:?}");
        assert!(b.width() > 590.0 && b.height() > 380.0, "{b:?}");
        assert!(left * 10 > pts.len() * 7, "{left} of {}", pts.len());
    }

    #[test]
    fn a_photo_made_bigger_turned_or_flipped_is_sewn_anew() {
        use crate::geom::{rotate_about, scale_about};
        let middle = P::new(0., 0.);
        let (was, _) = sewn(&design());
        let rows = |pts: &[P]| {
            let mut ys: Vec<i64> = pts.iter().map(|p| (p.y / 4.0).round() as i64).collect();
            ys.sort();
            ys.dedup();
            ys.len()
        };
        // Twice the size: twice the rows, as far apart as they were, each
        // twice as long. (Scaled, they'd be as many stitches, twice as far
        // apart.)
        let mut d = design();
        d.transform(&[0], scale_about(middle, 2.0, 2.0)).unwrap();
        let (big, _) = sewn(&d);
        assert!((3.6..4.4).contains(&(big.len() as f64 / was.len() as f64)), "{} from {}", big.len(), was.len());
        assert!(bounds(&big).width() > 1190.0);
        // Stretched: the rows as far apart, the picture stretched under them.
        let mut d = design();
        d.transform(&[0], scale_about(middle, 1.0, 2.0)).unwrap();
        let (tall, _) = sewn(&d);
        assert!((1.8..2.2).contains(&(tall.len() as f64 / was.len() as f64)), "{} from {}", tall.len(), was.len());
        assert!((1.8..2.2).contains(&(rows(&tall) as f64 / rows(&was) as f64)), "{} from {}", rows(&tall), rows(&was));
        // Turned a quarter: the picture and its rows turn with the frame
        // (its dark left is at the top now), the same stitches.
        let mut d = design();
        d.transform(&[0], rotate_about(middle, 90.)).unwrap();
        let (turned, _) = sewn(&d);
        let b = bounds(&turned);
        assert!(b.width() > 380.0 && b.width() <= 400.0 && b.height() > 590.0 && b.height() <= 600.0, "{b:?}");
        assert!(turned.len().abs_diff(was.len()) * 50 < was.len(), "{} from {}", turned.len(), was.len());
        let above = turned.iter().filter(|p| p.y < 0.0).count();
        assert!(above * 10 > turned.len() * 7, "{above} of {}", turned.len());
        // Flipped: so is the picture.
        let mut d = design();
        d.transform(&[0], scale_about(middle, -1.0, 1.0)).unwrap();
        let (flipped, left) = sewn(&d);
        assert!(left * 10 < flipped.len() * 3, "{left} of {}", flipped.len());
    }

    #[test]
    fn a_photos_settings_say_how_its_sewn() {
        let (was, left) = sewn(&design());
        let set = |change: &dyn Fn(&mut crate::params::Params)| {
            let mut d = design();
            change(&mut d.shapes[0].params);
            d.sync().unwrap();
            sewn(&d)
        };
        // Rows twice as far apart: half of them.
        let (wide, _) = set(&|p| p.spacing = Some(3.2));
        assert!(wide.len() * 10 < was.len() * 7, "{} from {}", wide.len(), was.len());
        // On dark cloth the thread is the picture's light, on its right.
        let (light, light_left) = set(&|p| p.dark = Some(true));
        assert!(left * 10 > was.len() * 7 && light_left * 10 < light.len() * 3, "{light_left} of {}", light.len());
        // Rows up and down: so run the running stitches of its light half
        // (the longest stitches there are), which ran across.
        let (upright, _) = set(&|p| p.angle = Some(90.0));
        let across = |pts: &[P]| {
            let long: Vec<P> = pts.windows(2).map(|w| w[1] - w[0]).filter(|d| d.len() > 20.0).collect();
            assert!(long.len() > 100, "{}", long.len());
            long.iter().filter(|d| d.x.abs() > d.y.abs()).count() as f64 / long.len() as f64
        };
        assert!(across(&was) > 0.9 && across(&upright) < 0.1, "{} {}", across(&was), across(&upright));
    }

    #[test]
    fn a_frame_thats_another_shape_sews_what_of_the_picture_is_inside_it() {
        let d = design();
        let pic = picture(&d.shapes[0].photo.clone().unwrap()).unwrap();
        // A disc 40 mm across.
        let disc: Polyline = (0..60)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::TAU / 60.0;
                P::new(200.0 * a.cos(), 200.0 * a.sin())
            })
            .collect();
        let lines = sew_frame(&pic, &[disc], FillRule::NonZero, &FlashOptions::default()).unwrap();
        let pts: Vec<P> = lines.into_iter().flatten().collect();
        assert!(pts.len() > 500);
        // (A row's stitches swing half a row to either side of it.)
        assert!(pts.iter().all(|p| p.len() < 200.0 + 10.0), "{:?}", pts.iter().map(|p| p.len()).fold(0.0, f64::max));
        assert!(pts.iter().any(|p| p.len() > 185.0));
        // The picture is upright over it and no wider than it has to be:
        // its dark left is the disc's left.
        let left = pts.iter().filter(|p| p.x < 0.0).count();
        assert!(left * 10 > pts.len() * 6, "{left} of {}", pts.len());
        // Too small a frame says so, rather than sewing a speck.
        let speck = vec![vec![P::new(0., 0.), P::new(30., 0.), P::new(30., 20.), P::new(0., 20.)]];
        assert!(sew_frame(&pic, &speck, FillRule::NonZero, &FlashOptions::default()).is_err());
    }

    #[test]
    fn a_photos_picture_is_decoded_once_however_often_its_planned() {
        let decoded = || DECODED.with(|d| d.get());
        let mut d = design();
        let before = decoded();
        let source = d.shapes[0].photo.clone().unwrap();
        let first = picture(&source).unwrap();
        assert_eq!(decoded(), before + 1);
        // Asked for again, it's the one already decoded: resized, set
        // otherwise and copied, its photo is planned from that.
        assert!(Arc::ptr_eq(&first, &picture(&source).unwrap()));
        d.transform(&[0], crate::geom::scale_about(P::new(0., 0.), 1.5, 1.5)).unwrap();
        d.shapes[0].params.contrast = Some(40.0);
        d.sync().unwrap();
        let copy = d.duplicate(&[0], P::new(100., 0.)).unwrap();
        assert!(Arc::ptr_eq(&first, &picture(&d.shapes[copy[0]].photo.clone().unwrap()).unwrap()));
        assert_eq!(decoded(), before + 1);
        // Its tones at a size are kept too: another angle is sewn from them.
        let tones = |angle: f64| {
            first.lines((60., 40.), &FlashOptions { angle, ..FlashOptions::default() }, None).unwrap();
            first.toned.lock().unwrap().last().unwrap().1.clone()
        };
        assert!(Arc::ptr_eq(&tones(0.0), &tones(45.0)));
    }

    #[test]
    fn a_photo_whose_picture_cant_be_read_or_isnt_there_says_so() {
        use base64::Engine;
        // Not an image: no stitches, and why. (Asked for twice, read once.)
        let broken = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b"not a picture"));
        let mut d = crate::document::Document::empty();
        d.add_photo(broken.into(), (60., 40.), (0., 0.), &FlashOptions::default().params(), [0, 0, 0]).unwrap();
        let before = DECODED.with(|c| c.get());
        let source = d.shapes[0].photo.clone().unwrap();
        assert!(picture(&source).is_err() && picture(&source).is_err());
        assert_eq!(DECODED.with(|c| c.get()), before + 1);
        let plan = d.plan();
        assert_eq!(plan.stitch_count(), 0);
        assert!(plan.notes.iter().any(|(i, n)| *i == 0 && n.starts_with("This photo isn't sewn")), "{:?}", plan.notes);
        // An object only called a photo is no photo: filled, as it would
        // be by any other name, with nothing said.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect id="photo" x="5" y="5" width="30" height="30" fill="#222"/></svg>"##;
        let d = crate::document::Document::from_svg(svg, "test", None).unwrap();
        assert_eq!(d.shapes[0].params.kind, None);
        let plan = d.plan();
        assert!(plan.stitch_count() > 500, "{}", plan.stitch_count());
        assert!(plan.notes.is_empty(), "{:?}", plan.notes);
        // A frame that names a picture the design hasn't got (shared
        // without its images): still a photo, filled meanwhile, and said.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><path id="photo" data-zigzag-photo="tl-photo-9" d="M5 5 L35 5 L35 35 L5 35 Z" fill="#222"/></svg>"##;
        let d = crate::document::Document::from_svg(svg, "test", None).unwrap();
        assert_eq!(d.shapes[0].params.kind, Some(crate::params::Kind::Photo));
        assert!(d.shapes[0].photo.is_none());
        let plan = d.plan();
        assert!(plan.stitch_count() > 500, "{}", plan.stitch_count());
        assert!(plan.notes.iter().any(|(_, n)| n.starts_with("This photo's picture isn't in the design")), "{:?}", plan.notes);
    }

    #[test]
    fn going_round_the_edge_takes_the_shorter_way() {
        assert_eq!(edge_path((40.0, 5.0), (40.0, 7.0), 40.0, 20.0), vec![]);
        assert_eq!(edge_path((38.0, 0.0), (40.0, 2.0), 40.0, 20.0), vec![(40.0, 0.0)]);
        assert_eq!(edge_path((40.0, 2.0), (38.0, 0.0), 40.0, 20.0), vec![(40.0, 0.0)]);
        assert_eq!(edge_path((0.0, 1.0), (1.0, 0.0), 40.0, 20.0), vec![(0.0, 0.0)]);
    }

    #[test]
    fn single_pixel_upsampling_and_degenerate_frames_are_handled() {
        // 1x1 dark image upsampled to 40x40 mm must stay dark across the whole tone grid.
        let one_px = vectorcraft_trace::Raster::from_fn(1, 1, |_, _| [10, 10, 10, 255]).encode_png();
        let img = Image::decode(&one_px).unwrap();
        let pic = Picture::of(&img);
        let t = pic.tones((40.0, 40.0), 0.25, None);
        assert!(t.tone.at(35.0, 35.0) > 0.5, "bottom-right corner should stay dark, got {}", t.tone.at(35.0, 35.0));

        // Extreme aspect ratio yielding height < 5 mm is rejected consistently.
        let strip = vectorcraft_trace::Raster::from_fn(200, 1, |_, _| [20, 20, 20, 255]).encode_png();
        let strip_img = Image::decode(&strip).unwrap();
        assert!(flash(&strip_img, &FlashOptions { width_mm: 50.0, ..Default::default() }).is_err());

        // Collinear 4-corner frame is rejected cleanly rather than dividing by zero.
        let flat = vec![vec![P::new(0., 0.), P::new(100., 0.), P::new(200., 0.), P::new(300., 0.)]];
        assert!(sew_frame(&pic, &flat, FillRule::NonZero, &FlashOptions::default()).is_err());
    }
}
