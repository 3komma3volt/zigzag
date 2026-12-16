//! Edge-preserving smoothing of continuous-tone images before they are quantised.
//!
//! A photo's tones run into each other, and its noise is as large as the step from one palette
//! colour to the next: quantised as it is, noise decides pixel by pixel which of two neighbouring
//! colours a pixel gets, and the trace is tens of thousands of specks. Each pixel is averaged with
//! its neighbours instead, each weighted by how alike it is (a bilateral filter: C. Tomasi and
//! R. Manduchi, "Bilateral Filtering for Gray and Color Images", 1998), so that noise within a tone
//! is averaged away while an edge between two tones stays where and as sharp as it was. Three
//! rounds, each along rows and then along columns, three pixels at a time.

use crate::{Raster, parallel_map};

/// Colours this far apart (levels, all channels together) count half as much as equal ones.
const ALIKE: f64 = 20.0;

/// How much a neighbour counts, by the squared distance between the two colours (all channels
/// together): `1 / (1 + d2 / ALIKE²)²`. Distances are whole numbers, so every value a pass can ask
/// for is worked out once here instead of once per pixel and neighbour.
fn weight_table() -> Vec<f64> {
    (0..=3 * 255 * 255usize).map(|d2| 1.0 / (1.0 + d2 as f64 / (ALIKE * ALIKE)).powi(2)).collect()
}

/// `v` rounded to the nearest level, halves up. The same as `v.round() as u8` for `0 <= v <= 255`,
/// without the library call that `round` is on targets that lack a rounding instruction.
fn level(v: f64) -> u8 {
    let whole = v as u8;
    whole.saturating_add(u8::from(v - f64::from(whole) >= 0.5))
}

/// The pixel at column `x` of `row`.
fn at(row: &[u8], x: usize) -> Option<&[u8]> {
    row.get(x * 4..x * 4 + 4)
}

/// One pass along rows (`dx = 1`) or columns (`dx = 0`), weighting by `weights` (see `weight_table`).
fn pass(src: &[u8], w: usize, h: usize, along_rows: bool, weights: &[f64]) -> Vec<u8> {
    let rows: Vec<usize> = (0..h).collect();
    let row = |y: usize| src.get(y * w * 4..(y + 1) * w * 4).unwrap_or_default();
    let done = parallel_map(&rows, |&y| {
        let cur = row(y);
        let (above, below) = (y.checked_sub(1).map(row), (y + 1 < h).then(|| row(y + 1)));
        let mut out = Vec::with_capacity(w * 4);
        for (x, p) in cur.as_chunks::<4>().0.iter().enumerate() {
            if p[3] < 128 {
                out.extend_from_slice(p);
                continue;
            }
            let near = if along_rows {
                [x.checked_sub(1).and_then(|x| at(cur, x)), at(cur, x + 1)]
            } else {
                [above.and_then(|r| at(r, x)), below.and_then(|r| at(r, x))]
            };
            let (mut sum, mut weight) = ([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])], 1.0);
            for q in near.into_iter().flatten().filter(|q| q[3] >= 128) {
                let d = |k: usize| i32::from(q[k]) - i32::from(p[k]);
                let d2 = (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)) as usize;
                let wt = weights.get(d2).copied().unwrap_or(0.0);
                for k in 0..3 {
                    sum[k] += wt * f64::from(q[k]);
                }
                weight += wt;
            }
            out.extend(sum.map(|v| level(v / weight)));
            out.push(p[3]);
        }
        out
    });
    done.concat()
}

/// `img` with the noise within its tones smoothed away and its edges kept.
pub(crate) fn smoothed(img: &Raster) -> Raster {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut rgba = img.rgba.clone();
    if rgba.len() == w * h * 4 {
        let weights = weight_table();
        for _ in 0..3 {
            rgba = pass(&pass(&rgba, w, h, true, &weights), w, h, false, &weights);
        }
    }
    Raster { width: img.width, height: img.height, rgba }
}

/// ZigZag: vote for each palette colour separately, giving neighbours
/// exponentially less weight with distance. Filtering the shared labels
/// keeps both sides of every edge together and cannot invent a new colour.
pub(crate) fn regions(q: &mut crate::Quantized, w: usize, width: f64) {
    // Bound the work on Automatic's initial, potentially full-tone palette.
    // ZigZag asks for at most ten colours on the limited-palette pass.
    if w == 0 || q.labels.is_empty() || !width.is_finite() || width < 0.5 || !(2..=16).contains(&q.palette.len()) {
        return;
    }
    // Each half-width halves the weight of a pixel's contribution. In a
    // uniform background a long stripe this wide gets about half the vote.
    let decay = 0.5_f32.powf(2.0 / width as f32);
    // Work on the palette together so the same samples can be used for
    // all colours and each finished pixel can be written back in place.
    match q.palette.len() {
        2..=4 => vote::<4>(&mut q.labels, w, decay),
        5..=8 => vote::<8>(&mut q.labels, w, decay),
        9..=12 => vote::<12>(&mut q.labels, w, decay),
        _ => vote::<16>(&mut q.labels, w, decay),
    }
}

/// Carry the exact forward sums across strips. On the return pass only
/// one strip needs to hold per-pixel votes. Splitting the longer side
/// keeps storage proportional to the short side times sqrt(long side).
fn vote<const N: usize>(labels: &mut [u16], w: usize, decay: f32) {
    let h = labels.len() / w;
    let across = w >= h;
    let (long, short) = (w.max(h), w.min(h));
    let span = long.isqrt().max(1);
    let strips = long.div_ceil(span);
    let zero = [0.0; N];
    let mut starts = vec![zero; strips * short];
    let mut scratch = vec![zero; span * short];

    // Forward along a row, resetting at transparent pixels. Each pixel
    // adds one vote for its original colour.
    let unit: [[f32; N]; N] = std::array::from_fn(|c| std::array::from_fn(|k| f32::from(k == c)));
    let forward = |sum: [f32; N], label: u16| {
        let Some(vote) = unit.get(label as usize) else { return zero };
        std::array::from_fn(|k| vote[k] + decay * sum[k])
    };
    // Fold in the next completed sum, subtracting the contribution
    // from this pixel and its predecessors to avoid counting it twice.
    let backward = |sum: &mut [f32; N], next: &mut Option<[f32; N]>, label: u16| {
        if label == crate::TRANSPARENT {
            *next = None;
            return;
        }
        if let Some(other) = next {
            for k in 0..N {
                sum[k] += decay * (other[k] - decay * sum[k]);
            }
        }
        *next = Some(*sum);
    };
    // Finish a horizontal row (or part of it), then accumulate downwards.
    let row = |src: &[u16], dst: &mut [[f32; N]], mut left, right: &mut Option<[f32; N]>, above: &mut [[f32; N]]| {
        for (&label, v) in src.iter().zip(dst.iter_mut()) {
            left = forward(left, label);
            *v = left;
        }
        for ((&label, v), top) in src.iter().zip(dst).zip(above).rev() {
            backward(v, right, label);
            if label != crate::TRANSPARENT {
                for k in 0..N {
                    v[k] += decay * top[k];
                }
            }
            *top = *v;
        }
    };

    // Save just the state entering each strip. For horizontal strips
    // the vertical sum needs the complete horizontal filter first.
    let mut top = vec![zero; if across { span } else { w }];
    if across {
        for (y, src) in labels.chunks_exact(w).enumerate() {
            let mut sum = zero;
            for (i, part) in src.chunks(span).take(strips - 1).enumerate() {
                sum = part.iter().copied().fold(sum, forward);
                starts[(i + 1) * h + y] = sum;
            }
        }
    } else {
        for (y, src) in labels.chunks_exact(w).take((strips - 1) * span).enumerate() {
            row(src, &mut scratch[..w], zero, &mut None, &mut top);
            if (y + 1) % span == 0 {
                let i = (y + 1) / span;
                starts[i * w..(i + 1) * w].copy_from_slice(&top);
            }
        }
    }

    let mut right = vec![None; if across { h } else { 0 }];
    let mut below = vec![None; top.len()];
    for (i, checkpoint) in starts.chunks_exact(short).enumerate().rev() {
        let start = i * span;
        let end = (start + span).min(long);
        let (xs, ys) = if across { (start..end, 0..h) } else { (0..w, start..end) };
        let cols = xs.len();
        if across {
            top.fill(zero);
            below.fill(None);
        } else {
            top.copy_from_slice(checkpoint);
        }
        for (j, y) in ys.clone().enumerate() {
            let src = &labels[y * w + xs.start..y * w + xs.end];
            let dst = &mut scratch[j * cols..(j + 1) * cols];
            if across {
                row(src, dst, checkpoint[y], &mut right[y], &mut top);
            } else {
                row(src, dst, zero, &mut None, &mut top);
            }
        }
        for (j, y) in ys.enumerate().rev() {
            let dst = &mut labels[y * w + xs.start..y * w + xs.end];
            let scores = &mut scratch[j * cols..(j + 1) * cols];
            for ((label, votes), bottom) in dst.iter_mut().zip(scores).zip(&mut below) {
                backward(votes, bottom, *label);
                if *label != crate::TRANSPARENT {
                    // Original colour wins ties, then palette order.
                    let mut best = votes[*label as usize];
                    for (k, &score) in votes.iter().enumerate() {
                        if score > best {
                            best = score;
                            *label = k as u16;
                        }
                    }
                }
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_keeps_the_palette_and_respects_transparent_gaps() {
        use crate::TRANSPARENT as gap;
        // A thin stripe amid colour 0, and one separated from it by transparency.
        let mut q = crate::Quantized {
            labels: [0, 0, 1, 0, 0, gap, 1, gap, 0, 0].repeat(5),
            palette: vec![[20; 3], [180; 3]],
        };
        let original = q.clone();
        regions(&mut q, 10, 0.0);
        assert_eq!(q, original);
        regions(&mut q, 10, 4.0);
        assert_eq!(q.palette, original.palette);
        assert_eq!(q.labels, [0, 0, 0, 0, 0, gap, 1, gap, 0, 0].repeat(5));
    }

    /// Full-image reference, one palette entry at a time. Border states
    /// and rounding must match even when a gap crosses a strip boundary.
    fn reference_regions(labels: &[u16], w: usize, colours: u16, width: f64) -> Vec<u16> {
        use crate::TRANSPARENT;
        let decay = 0.5_f32.powf(2.0 / width as f32);
        let mut out = labels.to_vec();
        let mut best = vec![0.0; labels.len()];
        for c in 0..colours {
            let mut v: Vec<f32> = labels.iter().map(|&l| f32::from(l == c)).collect();
            for (stride, vertical) in [(1, false), (w, true)] {
                let connected = |i: usize| {
                    (vertical || !i.is_multiple_of(w)) && labels[i] != TRANSPARENT && labels[i - stride] != TRANSPARENT
                };
                for i in stride..v.len() {
                    if connected(i) {
                        v[i] += decay * v[i - stride];
                    }
                }
                for i in (stride..v.len()).rev() {
                    if connected(i) {
                        v[i - stride] += decay * (v[i] - decay * v[i - stride]);
                    }
                }
            }
            for (i, &score) in v.iter().enumerate() {
                if labels[i] != TRANSPARENT && (score > best[i] || (score == best[i] && labels[i] == c)) {
                    best[i] = score;
                    out[i] = c;
                }
            }
        }
        out
    }

    #[test]
    fn region_strips_match_full_image_votes() {
        for (w, h) in [(1, 29), (35, 1), (23, 23), (71, 37), (31, 83)] {
            for n in [2, 5, 8, 9, 16] {
                let labels: Vec<u16> = (0..w * h).map(|i| {
                    let v = hash((i % w) as u32, (i / w) as u32, 7);
                    if v.is_multiple_of(11) { crate::TRANSPARENT } else { v as u16 % n }
                }).collect();
                for width in [0.5, 2.0, 7.0, 50.0] {
                    let mut q = crate::Quantized { labels: labels.clone(), palette: vec![[0; 3]; n as usize] };
                    regions(&mut q, w, width);
                    assert_eq!(q.labels, reference_regions(&labels, w, n, width), "{w}x{h}, {n} colours, width {width}");
                }
            }
        }
        // At half decay the two neighbours together equal the centre vote.
        let mut q = crate::Quantized { labels: vec![0, 1, 0], palette: vec![[0; 3]; 2] };
        regions(&mut q, 3, 2.0);
        assert_eq!(q.labels, [0, 1, 0]);
    }

    #[test]
    fn noise_goes_and_an_edge_stays() {
        // Left half about 60, right half about 160, with noise of ±6 on both.
        let img = Raster::from_fn(40, 20, |x, y| {
            let mut n = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
            n ^= n >> 15;
            n = n.wrapping_mul(0x2C1B_3C6D);
            let n = ((n >> 12) % 13) as u8;
            let v = if x < 20 { 54 + n } else { 154 + n };
            [v, v, v, 255]
        });
        let out = smoothed(&img);
        let spread = |r: &Raster, x0: u32, x1: u32| {
            let v: Vec<u8> = (0..20).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| r.pixel(x, y)[0]).collect();
            v.iter().max().unwrap() - v.iter().min().unwrap()
        };
        assert_eq!(spread(&img, 0, 20), 12);
        assert!(spread(&out, 0, 20) <= 6 && spread(&out, 20, 40) <= 6, "{} {}", spread(&out, 0, 20), spread(&out, 20, 40));
        // The edge is still one pixel sharp, where it was.
        assert!(out.pixel(19, 10)[0] < 70 && out.pixel(20, 10)[0] > 150);
    }

    /// The filter as it was before the weight table: the reference the fast pass must match byte for byte.
    fn reference(src: &[u8], w: usize, h: usize, along_rows: bool) -> Vec<u8> {
        let px = |x: usize, y: usize| src.get((y * w + x) * 4..(y * w + x) * 4 + 4);
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let Some(p) = px(x, y) else { continue };
                if p[3] < 128 {
                    out.extend_from_slice(p);
                    continue;
                }
                let near = if along_rows {
                    [(x > 0).then(|| (x - 1, y)), (x + 1 < w).then(|| (x + 1, y))]
                } else {
                    [(y > 0).then(|| (x, y - 1)), (y + 1 < h).then(|| (x, y + 1))]
                };
                let (mut sum, mut weight) = ([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])], 1.0);
                for q in near.into_iter().flatten().filter_map(|(x, y)| px(x, y)).filter(|q| q[3] >= 128) {
                    let d2: f64 = (0..3).map(|k| (f64::from(q[k]) - f64::from(p[k])).powi(2)).sum();
                    let wt = 1.0 / (1.0 + d2 / (ALIKE * ALIKE)).powi(2);
                    for k in 0..3 {
                        sum[k] += wt * f64::from(q[k]);
                    }
                    weight += wt;
                }
                out.extend(sum.map(|v| (v / weight).round() as u8));
                out.push(p[3]);
            }
        }
        out
    }

    fn reference_smoothed(img: &Raster) -> Vec<u8> {
        let (w, h) = (img.width as usize, img.height as usize);
        let mut rgba = img.rgba.clone();
        for _ in 0..3 {
            rgba = reference(&reference(&rgba, w, h, true), w, h, false);
        }
        rgba
    }

    fn hash(x: u32, y: u32, salt: u32) -> u32 {
        let mut n = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ salt.wrapping_mul(0xC2B2_AE3D);
        n ^= n >> 15;
        n = n.wrapping_mul(0x2C1B_3C6D);
        n ^= n >> 13;
        n.wrapping_mul(0x297A_2D39) ^ (n >> 16)
    }

    #[test]
    fn same_bytes_as_the_unoptimised_filter() {
        let inputs: Vec<(&str, Raster)> = vec![
            ("random colours", Raster::from_fn(61, 47, |x, y| [hash(x, y, 1) as u8, (hash(x, y, 2) >> 3) as u8, (hash(x, y, 3) >> 5) as u8, 255])),
            (
                "photo-like",
                Raster::from_fn(90, 70, |x, y| {
                    let base = ((x as f64 / 9.0).sin() * 60.0 + (y as f64 / 13.0).cos() * 60.0 + 128.0) as i32;
                    let v = (base + (hash(x, y, 4) % 9) as i32 - 4).clamp(0, 255) as u8;
                    [v, (i32::from(v) / 2 + 60) as u8, 255 - v, 255]
                }),
            ),
            ("gradient", Raster::from_fn(80, 33, |x, y| [(x * 3) as u8, (y * 7) as u8, (x + y) as u8, 255])),
            ("flat", Raster::from_fn(20, 20, |_, _| [40, 90, 200, 255])),
            ("extremes", Raster::from_fn(32, 32, |x, y| if hash(x, y, 5).is_multiple_of(2) { [0, 0, 0, 255] } else { [255, 255, 255, 255] })),
            (
                "holes and half alpha",
                Raster::from_fn(50, 40, |x, y| {
                    [hash(x, y, 6) as u8, (hash(x, y, 7) >> 8) as u8, 77, [0, 127, 128, 255, 255][(hash(x, y, 8) % 5) as usize]]
                }),
            ),
            ("one column", Raster::from_fn(1, 30, |_, y| [(y * 8) as u8, 5, 9, 255])),
            ("one row", Raster::from_fn(30, 1, |x, _| [(x * 8) as u8, 5, 9, 255])),
            ("one pixel", Raster::from_fn(1, 1, |_, _| [1, 2, 3, 255])),
            ("two by two", Raster::from_fn(2, 2, |x, y| [(x * 100) as u8, (y * 100) as u8, 3, 255])),
            ("wide", Raster::from_fn(257, 3, |x, y| [x as u8, (x / 2) as u8, y as u8, 255])),
        ];
        for (name, img) in &inputs {
            assert_eq!(smoothed(img).rgba, reference_smoothed(img), "{name}");
        }
    }

    #[test]
    fn same_bytes_for_every_pair_of_grey_levels() {
        // Every pixel next to every possible neighbour, one table for all of them (the picture
        // tests above run the three rounds).
        let weights = weight_table();
        for p in 0..=255u8 {
            for q in 0..=255u8 {
                // Grey, and a mixed pair, along a row (2x1) and along a column (1x2).
                for src in [[p, p, p, 255, q, q, q, 255], [p, q, p ^ q, 255, q, p, q ^ 0x5a, 255]] {
                    assert_eq!(pass(&src, 2, 1, true, &weights), reference(&src, 2, 1, true), "{p} {q}");
                    assert_eq!(pass(&src, 1, 2, false, &weights), reference(&src, 1, 2, false), "{p} {q}");
                }
            }
        }
    }

    #[test]
    fn level_is_round_for_every_value_that_can_occur() {
        for v in
            [0.0, 0.499_999_999_999_999_94, 0.5, 0.500_000_000_000_000_1, 1.499_999_999_999_999_8, 1.5, 127.5, 254.5, 254.999_999_999_999_97, 255.0]
        {
            assert_eq!(level(v), v.round() as u8, "{v}");
        }
        // Values a hair either side of every half, where a wrong rounding would show.
        for k in 0..255 {
            let half = f64::from(k) + 0.5;
            for v in [half, f64::from_bits(half.to_bits() - 1), f64::from_bits(half.to_bits() + 1)] {
                assert_eq!(level(v), v.round() as u8, "{v}");
            }
        }
        for i in 0..=255 * 4096u32 {
            let v = f64::from(i) / 4096.0;
            assert_eq!(level(v), v.round() as u8, "{v}");
        }
    }

    #[test]
    fn transparent_pixels_and_odd_sizes_pass_through() {
        let img = Raster::from_fn(3, 1, |x, _| [10 * x as u8, 0, 0, if x == 1 { 0 } else { 255 }]);
        let out = smoothed(&img);
        assert_eq!(out.pixel(1, 0), [10, 0, 0, 0]);
        assert_eq!((out.width, out.height, out.rgba.len()), (3, 1, 12));
        let broken = Raster { width: 4, height: 4, rgba: vec![0; 7] };
        assert_eq!(smoothed(&broken).rgba.len(), 7);
    }
}
