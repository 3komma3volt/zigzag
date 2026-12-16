//! Running a [`Model`] with tract.

use super::*;
use anyhow::{Context, anyhow};
use tract_linalg::multithread::{Executor, multithread_tract_scope};
use tract_onnx::prelude::*;
use zigzag::trace::Image;

type Runnable = Arc<TypedRunnableModel>;

/// A model, loaded and ready (loading takes seconds: keep it).
pub struct Matte {
    model: &'static Model,
    runnable: Runnable,
    /// The threads it's run on (see [`threads`]).
    pool: Executor,
}

/// How many threads a model's run on: every core, unless
/// `ZIGZAG_MATTE_THREADS` says (1 is how tract runs by itself).
pub fn threads() -> usize {
    std::env::var("ZIGZAG_MATTE_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n: &usize| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

impl Matte {
    pub fn load(path: &Path, model: &'static Model) -> Result<Matte> {
        model.verify(path)?;
        let s = model.size;
        let runnable = tract_onnx::onnx()
            .model_for_path(path)
            .with_context(|| format!("reading {}", path.display()))?
            .with_input_fact(0, f32::fact([1, 3, s, s]).into())?
            .into_optimized()?
            .into_runnable()?;
        let n = threads();
        let pool = if n > 1 {
            Executor::multithread_with_name(n, "zigzag-matte")
        } else {
            Executor::SingleThread
        };
        Ok(Matte {
            model,
            runnable,
            pool,
        })
    }

    /// How much of each pixel of `img` is its subject, 0 (background) to
    /// 255, row by row.
    pub fn mask(&self, img: &Image) -> Result<Vec<u8>> {
        self.mask_unless(img, &std::sync::atomic::AtomicBool::new(false))
    }

    /// [`Matte::mask`], given up (an error) as soon as `stop` is set: it's
    /// looked at between each of the model's steps.
    pub fn mask_unless(
        &self,
        img: &Image,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<u8>> {
        let m = self.model;
        let size = m.size;
        let (w, h) = img.size();
        let (w, h) = (w as usize, h as usize);
        let rgba = img.rgba();
        // The picture at the model's size (on white where it's
        // see-through), each channel as it was trained on.
        let small: Vec<_> = (0..3)
            .map(|c| {
                resize_with(w, h, size, size, |i| {
                    let a = f32::from(rgba[4 * i + 3]) / 255.;
                    f32::from(rgba[4 * i + c]) * a / 255. + 1. - a
                })
            })
            .collect();
        let input: Tensor =
            tract_ndarray::Array4::from_shape_fn((1, 3, size, size), |(_, c, y, x)| {
                (small[c][y * size + x] - m.mean[c]) / m.std[c]
            })
            .into();
        let mut state = tract_onnx::tract_core::plan::SimplePlan::spawn(&self.runnable)?;
        let out = multithread_tract_scope(self.pool.clone(), || {
            state.run_plan_with_eval(tvec!(input.into()), |ctx, op_state, node, inputs| {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(anyhow!(STOPPED));
                }
                tract_onnx::tract_core::plan::eval(ctx, op_state, node, inputs)
            })
        })?;
        let raw = out
            .first()
            .ok_or_else(|| anyhow!("the model gave nothing back"))?
            .to_plain_array_view::<f32>()?;
        let shape = raw.shape().to_vec();
        if shape.len() < 2
            || shape[shape.len() - 2] != size
            || shape[shape.len() - 1] != size
            || raw.len() != size * size
        {
            return Err(anyhow!("the model gave back {shape:?}"));
        }
        let found = post(raw.iter().copied(), m.post);
        Ok(resize(&found, size, size, w, h)
            .into_iter()
            .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect())
    }
}

/// A model's output, 0 to 1, as `post` says.
fn post(raw: impl Iterator<Item = f32> + Clone, post: Post) -> Vec<f32> {
    match post {
        Post::Sigmoid => raw
            .map(|v| 1.0 / (1.0 + (-v.clamp(-60.0, 60.0)).exp()))
            .collect(),
        Post::MinMax => {
            let (lo, hi) = raw
                .clone()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                });
            let span = (hi - lo).max(1e-8);
            raw.map(|v| (v - lo) / span).collect()
        }
    }
}

/// `v` (`w` × `h`) at `tw` × `th`, bilinear.
fn resize(v: &[f32], w: usize, h: usize, tw: usize, th: usize) -> Vec<f32> {
    resize_with(w, h, tw, th, |i| v[i])
}

fn resize_with(w: usize, h: usize, tw: usize, th: usize, v: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(tw * th);
    let (sx, sy) = (w as f32 / tw as f32, h as f32 / th as f32);
    for ty in 0..th {
        let y = ((ty as f32 + 0.5) * sy - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, fy) = (y.floor() as usize, y.fract());
        let y1 = (y0 + 1).min(h - 1);
        for tx in 0..tw {
            let x = ((tx as f32 + 0.5) * sx - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, fx) = (x.floor() as usize, x.fract());
            let x1 = (x0 + 1).min(w - 1);
            let top = v(y0 * w + x0) * (1.0 - fx) + v(y0 * w + x1) * fx;
            let bottom = v(y1 * w + x0) * (1.0 - fx) + v(y1 * w + x1) * fx;
            out.push(top * (1.0 - fy) + bottom * fy);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_a_flat_picture_flat_and_an_edge_where_it_was() {
        let flat = vec![0.25; 6 * 4];
        assert!(
            resize(&flat, 6, 4, 13, 9)
                .iter()
                .all(|v| (v - 0.25).abs() < 1e-6)
        );
        // Left half 0, right half 1, made twice as big: still split down the middle.
        let half: Vec<f32> = (0..4 * 8)
            .map(|i| if i % 8 < 4 { 0.0 } else { 1.0 })
            .collect();
        let big = resize(&half, 8, 4, 16, 8);
        assert_eq!(big[0], 0.0);
        assert_eq!(big[15], 1.0);
        assert!(big[7] < 0.5 && big[8] > 0.5, "{:?}", &big[..16]);
    }

    #[test]
    fn a_models_output_becomes_0_to_1() {
        let v = [-2.0f32, 0.0, 2.0];
        let s = post(v.iter().copied(), Post::Sigmoid);
        assert!(
            s[0] < 0.2 && (s[1] - 0.5).abs() < 1e-6 && s[2] > 0.8,
            "{s:?}"
        );
        assert_eq!(post(v.iter().copied(), Post::MinMax), vec![0.0, 0.5, 1.0]);
        // (All the same: none of it's a subject, not a division by nothing.)
        assert!(
            post([3.0f32; 4].into_iter(), Post::MinMax)
                .iter()
                .all(|v| v.is_finite())
        );
    }

    /// A model itself, on a picture of a dark disc on white: its subject's
    /// the disc; and how long it took. (Needs the model's file:
    /// ZIGZAG_MATTE_MODEL=path, and ZIGZAG_MATTE_ID=its id, BiRefNet lite
    /// if not given. ZIGZAG_MATTE_PICTURE=a picture of your own, timed too.)
    #[test]
    #[ignore]
    fn the_model_finds_a_disc_on_white() {
        let path = std::env::var("ZIGZAG_MATTE_MODEL").expect("ZIGZAG_MATTE_MODEL");
        let id = std::env::var("ZIGZAG_MATTE_ID").unwrap_or_else(|_| BIREFNET_LITE.id.into());
        let m = model(&id).expect("ZIGZAG_MATTE_ID: one of the models");
        let png = vectorcraft_trace::Raster::from_fn(200, 160, |x, y| {
            let (fx, fy) = (x as f64 - 100.0, y as f64 - 80.0);
            if fx * fx + fy * fy < 50.0 * 50.0 {
                [40, 60, 160, 255]
            } else {
                [250, 250, 250, 255]
            }
        })
        .encode_png();
        let img = Image::decode(&png).unwrap();
        let t = std::time::Instant::now();
        let matte = Matte::load(Path::new(&path), m).unwrap();
        eprintln!(
            "{}: loaded in {:.1?}, {} threads",
            m.title,
            t.elapsed(),
            threads()
        );
        let t = std::time::Instant::now();
        let mask = matte.mask(&img).unwrap();
        eprintln!("{}: the disc in {:.1?}", m.title, t.elapsed());
        assert_eq!(mask.len(), 200 * 160);
        assert!(
            mask[80 * 200 + 100] > 200,
            "the disc's middle: {}",
            mask[80 * 200 + 100]
        );
        assert!(mask[5 * 200 + 5] < 50, "the corner: {}", mask[5 * 200 + 5]);
        if let Ok(own) = std::env::var("ZIGZAG_MATTE_PICTURE") {
            let img = Image::decode(&std::fs::read(&own).unwrap()).unwrap();
            let t = std::time::Instant::now();
            let mask = matte.mask(&img).unwrap();
            let kept = mask.iter().filter(|&&v| v > 127).count() as f64 / mask.len() as f64;
            eprintln!(
                "{}: {own} ({:?}) in {:.1?}, {:.0}% kept",
                m.title,
                img.size(),
                t.elapsed(),
                kept * 100.0
            );
        }
    }
}
