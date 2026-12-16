//! Line detection for Trace Image, adapted from MJLHThomassen's PR #115.
use super::{Image, Raster};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

/// How a line drawing finds its lines ([`sketch`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "gui-gl", derive(serde::Serialize, serde::Deserialize))]
pub enum LineMethod {
    /// A difference of Gaussians: the picture blurred a little less what
    /// it is blurred more, dark where an edge's dark side is. Soft lines,
    /// as a pencil sketch.
    Dog,
    /// The same, its difference made sharper (Winnemöller's XDoG): bold
    /// lines, and the darkest parts filled, as an ink drawing.
    Xdog,
    /// Canny's edges: one clean line along each edge, the strong ones and
    /// the weaker ones joined to them, few specks.
    Canny,
}

impl LineMethod {
    pub const ALL: [LineMethod; 3] = [LineMethod::Dog, LineMethod::Xdog, LineMethod::Canny];
}

/// What [`sketch`] does: its method and that method's settings. Those it
/// doesn't use are left alone. [`LineFinder::new`] sets them from one
/// `detail`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineFinder {
    pub method: LineMethod,
    /// How much the picture is blurred before its lines are looked for:
    /// pixels in a picture 600 pixels across (as much more in a bigger
    /// one), the less for finer lines.
    pub blur: f64,
    /// DoG, XDoG: how many times as much the second blur is.
    pub ratio: f64,
    /// DoG: how much darker (0–255) an edge's side must be to be drawn.
    /// XDoG: how dark (0–100 %, of black) a part must come out to be drawn.
    /// Canny: how strong (0–255, from one side to the other) an edge
    /// must be to start a line.
    pub threshold: f64,
    /// XDoG: how much its edges are sharpened.
    pub sharpness: f64,
    /// Canny: how strong, as a percentage of `threshold`, an edge must be
    /// to carry on a line.
    pub low: f64,
}

impl LineFinder {
    /// `method`'s settings for `detail`, 0–100, as
    /// [`super::TraceOptions::detail`]: more finds finer edges, and more of them.
    pub fn new(method: LineMethod, detail: f64) -> LineFinder {
        let d = (if detail.is_finite() {
            detail.clamp(0.0, 100.0)
        } else {
            60.0
        }) / 100.0;
        LineFinder {
            method,
            blur: 3.0 - 2.2 * d,
            ratio: 1.6,
            threshold: match method {
                LineMethod::Dog => 7.0 - 5.0 * d,
                LineMethod::Xdog => 45.0 + 10.0 * d,
                LineMethod::Canny => 80.0 - 50.0 * d,
            },
            sharpness: 20.0,
            low: 40.0,
        }
    }

    /// Its blur in `img`'s own pixels.
    fn sigma(&self, w: u32, h: u32) -> f32 {
        let scale = (w.max(h) as f32 / 600.0).max(1.0);
        (self.blur.clamp(0.3, 20.0) as f32) * scale
    }
}

/// A picture as a line drawing: black lines on white where its light and
/// dark change (its edges, and the lines drawn in it), the rest white,
/// found as `f` says.
pub fn sketch(img: &Image, f: &LineFinder) -> Image {
    SketchCache::default().render(img, f).expect("fresh sketch")
}

/// Blurs for one edited picture and set of radii. Changing just the
/// threshold, sharpness or weak-edge cutoff can reuse both planes.
#[derive(Default)]
pub struct SketchCache {
    planes: OnceLock<Option<Planes>>,
    stop: AtomicBool,
}

struct Planes {
    w: u32,
    h: u32,
    sigma: f32,
    near: Vec<f32>,
    far: Vec<f32>,
}

impl SketchCache {
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Use a new cache if the source, method, blur or blur ratio changes.
    pub fn render(&self, img: &Image, f: &LineFinder) -> Option<Image> {
        let planes = self
            .planes
            .get_or_init(|| prepare(img, f, &self.stop))
            .as_ref()?;
        if self.cancelled() || (planes.far.is_empty() && f.method != LineMethod::Canny) {
            return None;
        }
        Some(draw(planes, f))
    }
}

fn prepare(img: &Image, f: &LineFinder, stop: &AtomicBool) -> Option<Planes> {
    // Bound the Gaussian work on large scans. Average source pixels
    // before detection so a thin stroke between samples still contributes.
    let (sw, sh) = img.size();
    let scale = (sw.max(sh) as f64 / 1800.).max(1.);
    let w = ((sw as f64 / scale).round() as u32).max(1);
    let h = ((sh as f64 / scale).round() as u32).max(1);
    let (wu, hu) = (w as usize, h as usize);
    let mut grey = Vec::with_capacity(wu * hu);
    for y in 0..h {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let top = y as u64 * sh as u64 / h as u64;
        let bottom = (y + 1) as u64 * sh as u64 / h as u64;
        for x in 0..w {
            let left = x as u64 * sw as u64 / w as u64;
            let right = (x + 1) as u64 * sw as u64 / w as u64;
            let mut total = 0.;
            for sy in top..bottom {
                for sx in left..right {
                    let [r, g, b, a] = img.raster.pixel(sx as u32, sy as u32);
                    let l = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
                    total += 255. + (l - 255.) * f32::from(a) / 255.;
                }
            }
            grey.push(total / ((right - left) * (bottom - top)) as f32);
        }
    }
    let sigma = f.sigma(w, h);
    let ratio = f.ratio.clamp(1.05, 10.0) as f32;
    let near = blur(&grey, wu, hu, sigma, stop)?;
    let far = if f.method == LineMethod::Canny {
        Vec::new()
    } else {
        blur(&grey, wu, hu, sigma * ratio, stop)?
    };
    Some(Planes { w, h, sigma, near, far })
}

fn draw(planes: &Planes, f: &LineFinder) -> Image {
    let (w, h, sigma) = (planes.w, planes.h, planes.sigma);
    let (wu, hu) = (w as usize, h as usize);
    let (near, far) = (&planes.near, &planes.far);
    let dark: Vec<bool> = match f.method {
        LineMethod::Dog => {
            let threshold = f.threshold.max(0.0) as f32;
            near.iter()
                .zip(far)
                .map(|(a, b)| a - b < -threshold)
                .collect()
        }
        LineMethod::Xdog => {
            let p = f.sharpness.max(0.0) as f32;
            // (Dark where it comes out darker than the threshold, black 0.)
            let cut = 255.0 * (1.0 - f.threshold.clamp(0.0, 100.0) as f32 / 100.0);
            near.iter()
                .zip(far)
                .map(|(a, b)| (1.0 + p) * a - p * b < cut)
                .collect()
        }
        LineMethod::Canny => canny(
            near,
            wu,
            hu,
            sigma,
            f,
            canny_half_width(w, h),
        ),
    };
    let mut rgba = Vec::with_capacity(wu * hu * 4);
    for d in dark {
        let v = if d { 0 } else { 255 };
        rgba.extend_from_slice(&[v, v, v, 255]);
    }
    Image {
        raster: Raster {
            width: w,
            height: h,
            rgba,
        },
    }
}

/// How far (pixels) each side of an edge Canny's line is drawn in `img`:
/// a line's as thick in a big picture as in a small one.
fn canny_half_width(w: u32, h: u32) -> usize {
    ((w.max(h) as f32 / 600.0).round() as usize).max(1)
}

/// Canny's edges of `v` (`w` × `h`, blurred `sigma`): the strength of its change
/// (Sobel), kept only where it's strongest across the edge, then those
/// over `f.threshold`, and those over `f.low` % of it joined to them;
/// drawn `half` pixels each side.
fn canny(v: &[f32], w: usize, h: usize, sigma: f32, f: &LineFinder, half: usize) -> Vec<bool> {
    let n = w * h;
    let mut out = vec![false; n];
    if w < 3 || h < 3 {
        return out;
    }
    let at = |x: usize, y: usize| v[y * w + x];
    let mut mag = vec![0f32; n];
    let mut dir = vec![0u8; n];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1));
            let gy = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1));
            // (A quarter, the change a pixel; times as much as blurring
            // `sigma` takes off a step's: a step of 255 is 255, however
            // much it's blurred.)
            mag[y * w + x] =
                (gx * gx + gy * gy).sqrt() / 4.0 * sigma * (2.0 * std::f32::consts::PI).sqrt();
            // The edge's direction across, in four: 0°, 45°, 90°, 135°.
            let a = gy.atan2(gx).to_degrees().rem_euclid(180.0);
            dir[y * w + x] = (((a + 22.5) / 45.0) as u8) % 4;
        }
    }
    let high = f.threshold.max(0.0) as f32;
    let low = high * (f.low.clamp(0.0, 100.0) as f32 / 100.0);
    // 0 none, 1 weak, 2 strong.
    let mut kind = vec![0u8; n];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let m = mag[i];
            if m == 0.0 || m < low {
                continue;
            }
            let (a, b) = match dir[i] {
                0 => (i - 1, i + 1),
                1 => (i - w - 1, i + w + 1),
                2 => (i - w, i + w),
                _ => (i - w + 1, i + w - 1),
            };
            if m >= mag[a] && m >= mag[b] {
                kind[i] = if m >= high { 2 } else { 1 };
            }
        }
    }
    // The strong, and the weak that touch them.
    let mut line = vec![false; n];
    let mut todo: Vec<usize> = (0..n).filter(|&i| kind[i] == 2).collect();
    for &i in &todo {
        line[i] = true;
    }
    while let Some(i) = todo.pop() {
        let (x, y) = (i % w, i / w);
        for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let j = ny * w + nx;
                if kind[j] == 1 && !line[j] {
                    line[j] = true;
                    todo.push(j);
                }
            }
        }
    }
    // Drawn thicker, `half` each side.
    for y in 0..h {
        for x in 0..w {
            if line[y * w + x] {
                for ny in y.saturating_sub(half)..=(y + half).min(h - 1) {
                    for nx in x.saturating_sub(half)..=(x + half).min(w - 1) {
                        out[ny * w + nx] = true;
                    }
                }
            }
        }
    }
    out
}

/// `v` (`w` × `h`) blurred by a Gaussian of `sigma` pixels, each way in
/// turn. (Any `sigma`, not only whole pixels: a line drawing changes
/// smoothly as its blur does.)
fn blur(v: &[f32], w: usize, h: usize, sigma: f32, stop: &AtomicBool) -> Option<Vec<f32>> {
    let r = (3.0 * sigma).ceil().max(1.0) as isize;
    let kernel: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / sum).collect();
    let mut a = vec![0.0; v.len()];
    let mut b = vec![0.0; v.len()];
    // Apply one tap to a contiguous row at a time. This keeps the same
    // addition order for each pixel and lets the compiler vectorize it.
    let r = r as usize;
    let mut padded = vec![0.0; w + 2 * r];
    for (src, dst) in v.chunks_exact(w).zip(a.chunks_exact_mut(w)) {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        padded[..r].fill(src[0]);
        padded[r..r + w].copy_from_slice(src);
        padded[r + w..].fill(src[w - 1]);
        for (k, &weight) in kernel.iter().enumerate() {
            accumulate(dst, &padded[k..k + w], weight);
        }
    }
    for (y, dst) in b.chunks_exact_mut(w).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        for (k, &weight) in kernel.iter().enumerate() {
            let row = (y + k).saturating_sub(r).min(h - 1) * w;
            accumulate(dst, &a[row..row + w], weight);
        }
    }
    Some(b)
}

#[inline]
fn accumulate(dst: &mut [f32], src: &[f32], weight: f32) {
    for (d, &s) in dst.iter_mut().zip(src) {
        *d += s * weight;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{LineDrawing, TraceOptions, trace_lines};
    /// A dark disc on white, shaded, `w` × `w` * 2 / 3.
    fn disc(w: u32) -> Image {
        let h = w * 2 / 3;
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
                let inside = dx * dx + dy * dy < (h as f32 / 3.0).powi(2);
                let v = if inside {
                    (40.0 + 80.0 * x as f32 / w as f32) as u8
                } else {
                    255
                };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        Image {
            raster: Raster {
                width: w,
                height: h,
                rgba,
            },
        }
    }

    fn dark(s: &Image) -> usize {
        s.rgba().chunks_exact(4).filter(|p| p[0] == 0).count()
    }

    #[test]
    fn row_blur_matches_clamped_convolution_even_at_the_edges() {
        for (w, h) in [(1, 5), (6, 1), (11, 7), (79, 67)] {
            let pixels: Vec<f32> = (0..w * h).map(|i| (i * 37 % 251) as f32).collect();
            let sigma = 2.5f32;
            let radius = (3. * sigma).ceil() as isize;
            let weights: Vec<_> = (-radius..=radius)
                .map(|i| (-(i * i) as f32 / (2. * sigma * sigma)).exp())
                .collect();
            let sum: f32 = weights.iter().sum();
            let mut expected = pixels.clone();
            for (stride, size) in [(1, w), (w, h)] {
                let src = expected.clone();
                for (i, value) in expected.iter_mut().enumerate() {
                    let pos = (i / stride) % size;
                    *value = 0.;
                    for (k, weight) in weights.iter().enumerate() {
                        let q = (pos as isize + k as isize - radius).clamp(0, size as isize - 1);
                        *value += src[i - pos * stride + q as usize * stride] * (weight / sum);
                    }
                }
            }
            assert_eq!(
                blur(&pixels, w, h, sigma, &AtomicBool::new(false)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn threshold_changes_reuse_the_planes_and_cancellation_discards_them() {
        let img = disc(200);
        for method in LineMethod::ALL {
            let cache = SketchCache::default();
            let mut f = LineFinder::new(method, 60.);
            cache.render(&img, &f).unwrap();
            let old = cache.planes.get().unwrap().as_ref().unwrap().near.as_ptr();
            f.threshold *= 0.7;
            assert_eq!(
                cache.render(&img, &f).unwrap().rgba(),
                sketch(&img, &f).rgba()
            );
            assert_eq!(
                cache.planes.get().unwrap().as_ref().unwrap().near.as_ptr(),
                old
            );
            cache.cancel();
            assert!(cache.render(&img, &f).is_none());
            let cancelled = SketchCache::default();
            cancelled.cancel();
            assert!(cancelled.render(&img, &f).is_none());
        }
    }

    #[test]
    fn a_sketch_has_lines_at_every_detail_and_size() {
        // (Where its two blurs once came out the same, rounded to whole
        // pixels, and it drew nothing: 72–84 % at 500 pixels, 88–98 % at 800.)
        for (w, details) in [(500, 72..=84), (800, 88..=98)] {
            let img = disc(w);
            for d in details.step_by(2) {
                let s = sketch(&img, &LineFinder::new(LineMethod::Dog, f64::from(d)));
                assert!(dark(&s) > 0, "{w} px at {d} %");
            }
        }
        // Every method, all its detail.
        let img = disc(300);
        for m in LineMethod::ALL {
            for d in [0.0, 50.0, 100.0] {
                let s = sketch(&img, &LineFinder::new(m, d));
                let n = dark(&s);
                assert!(n > 0 && n < 300 * 200 / 2, "{m:?} at {d} %: {n} dark");
            }
        }
    }

    #[test]
    fn a_sketch_changes_little_as_its_detail_does() {
        // (Its blur isn't rounded to whole pixels: no jumps.)
        let img = disc(500);
        let n = |d: f64| dark(&sketch(&img, &LineFinder::new(LineMethod::Dog, d))) as f64;
        for d in (60..98).step_by(4) {
            let (a, b) = (n(f64::from(d)), n(f64::from(d) + 2.0));
            assert!((a - b).abs() / a.max(b) < 0.2, "{d} %: {a} to {b}");
        }
    }

    #[test]
    fn canny_draws_the_edge_and_not_the_middle() {
        let img = disc(300);
        let s = sketch(&img, &LineFinder::new(LineMethod::Canny, 60.0));
        let at = |x: u32, y: u32| s.rgba()[((y * 300 + x) * 4) as usize] == 0;
        // The disc's left edge, 150 − 66 = 84 across, on its middle row.
        assert!((78..92).any(|x| at(x, 100)), "its edge");
        assert!(!at(150, 100), "its middle");
        assert!(!at(5, 5), "the white round it");
    }

    #[test]
    fn detected_lines_sew_as_runs_or_satins() {
        for method in LineMethod::ALL {
            let ink = sketch(&disc(300), &LineFinder::new(method, 60.));
            for satin_mm in [None, Some(1.5)] {
                let drawing = LineDrawing {
                    threshold: 128,
                    satin_mm,
                };
                let traced = trace_lines(&ink, &TraceOptions::default(), drawing).unwrap();
                assert_eq!(traced.shapes, 0);
                assert!(traced.lines > 0);
                let doc = crate::document::Document::from_svg(&traced.svg, "lines", None).unwrap();
                assert!(doc.plan().stitch_count() > 0);
            }
        }
    }
}
