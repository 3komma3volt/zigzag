//! Clean up a cached foreground mask without running the model again.
//! Adapted from MJLHThomassen's Trace Image work in PR #115.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "gui-gl", derive(serde::Serialize, serde::Deserialize))]
pub struct MaskOptions {
    /// How sure the model must be that a pixel is the subject, 0–254:
    /// lower keeps faint lines, higher leaves out more of the background.
    pub strength: f64,

    /// Radius in source pixels for closing gaps in the outline.
    pub fill_gaps: f64,
    /// Keep parts of the subject apart from its largest (of
    /// `min_area` pixels or more), not only its largest.
    pub keep_all: bool,
    /// With `keep_all`: smaller parts than this (pixels) are specks.
    pub min_area: f64,
}

impl Default for MaskOptions {
    fn default() -> Self {
        Self {
            strength: 40.,
            fill_gaps: 0.,
            keep_all: false,
            min_area: 1000.,
        }
    }
}

/// The model's `raw` mask (`w` × `h`, 0–255 a pixel) made clean, as `a`
/// says: what's surer than its strength, its gaps filled and its holes,
/// and only its largest part (or its parts not specks). 0 or 255 a pixel.
pub fn clean_mask(raw: &[u8], w: u32, h: u32, a: &MaskOptions) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    if w.checked_mul(h) != Some(raw.len()) || raw.is_empty() {
        return Vec::new();
    }
    let r = (a.fill_gaps.clamp(0.0, 40.0).round() as usize).min(w.min(h));
    // (Room round it, so the filling and the flood behave at its edges.)
    let pad = r + 2;
    let (pw, ph) = (w + 2 * pad, h + 2 * pad);
    let mut m = vec![false; pw * ph];
    let strength = a.strength.clamp(0.0, 254.0);
    for y in 0..h {
        for x in 0..w {
            m[(y + pad) * pw + x + pad] = f64::from(raw[y * w + x]) > strength;
        }
    }
    if r > 0 {
        // Closed: grown by `r` then shrunk by it (a square each way).
        m = square_pass(&m, pw, ph, r, true);
        m = square_pass(&m, pw, ph, r, false);
    }
    // Holes filled: what isn't reached from the edge through what isn't it.
    let mut outside = vec![false; pw * ph];
    let mut todo = vec![0usize];
    outside[0] = true;
    while let Some(i) = todo.pop() {
        let (x, y) = (i % pw, i / pw);
        for (nx, ny) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if nx < pw && ny < ph {
                let j = ny * pw + nx;
                if !m[j] && !outside[j] {
                    outside[j] = true;
                    todo.push(j);
                }
            }
        }
    }
    for (v, o) in m.iter_mut().zip(&outside) {
        *v = !o;
    }
    drop(outside);
    // Its parts (touching at a corner is touching).
    let mut part = vec![0u32; pw * ph];
    let mut sizes = vec![0usize];
    for start in 0..pw * ph {
        if !m[start] || part[start] != 0 {
            continue;
        }
        let id = sizes.len() as u32;
        let mut n = 0;
        part[start] = id;
        todo.push(start);
        while let Some(i) = todo.pop() {
            n += 1;
            let (x, y) = ((i % pw) as isize, (i / pw) as isize);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= pw as isize || ny >= ph as isize {
                        continue;
                    }
                    let j = ny as usize * pw + nx as usize;
                    if m[j] && part[j] == 0 {
                        part[j] = id;
                        todo.push(j);
                    }
                }
            }
        }
        sizes.push(n);
    }
    let largest = (1..sizes.len()).max_by_key(|&k| sizes[k]).unwrap_or(0);
    let keep = |id: u32| {
        id != 0
            && if a.keep_all {
                sizes[id as usize] as f64 >= a.min_area || id as usize == largest
            } else {
                id as usize == largest
            }
    };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            out.push(if keep(part[(y + pad) * pw + x + pad]) {
                255
            } else {
                0
            });
        }
    }
    out
}

/// `m` (`w` × `h`) grown (`grow`) or shrunk by a square `r` each way: a
/// pass along the rows and one down the columns, each a running count.
fn square_pass(m: &[bool], w: usize, h: usize, r: usize, grow: bool) -> Vec<bool> {
    let line = |src: &[bool],
                dst: &mut [bool],
                n: usize,
                lines: usize,
                at: &dyn Fn(usize, usize) -> usize| {
        for l in 0..lines {
            // How many of the window are set, the window `i - r ..= i + r`
            // (what's past the ends counting as unset).
            let mut count = (0..=r.min(n - 1)).filter(|&i| src[at(l, i)]).count();
            for i in 0..n {
                let full = 2 * r + 1;
                dst[at(l, i)] = if grow { count > 0 } else { count == full };
                if i + r + 1 < n && src[at(l, i + r + 1)] {
                    count += 1;
                }
                if i >= r && src[at(l, i - r)] {
                    count -= 1;
                }
            }
        }
    };
    let mut a = vec![false; m.len()];
    line(m, &mut a, w, h, &|l, i| l * w + i);
    let mut b = vec![false; m.len()];
    line(&a, &mut b, h, w, &|l, i| i * w + l);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_mask_is_made_clean_as_asked() {
        // 40 × 20: a block with a hole in it and, two pixels off, a smaller one; a faint
        // block, and a speck.
        let (w, h) = (40u32, 20u32);
        let mut raw = vec![0u8; (w * h) as usize];
        let mut set = |x0: u32, y0: u32, x1: u32, y1: u32, v: u8| {
            for y in y0..y1 {
                for x in x0..x1 {
                    raw[(y * w + x) as usize] = v;
                }
            }
        };
        set(2, 2, 10, 12, 255);
        // (Smaller than the first: its largest part is the first.)
        set(12, 2, 20, 10, 255);
        set(6, 6, 8, 8, 0);
        set(25, 2, 35, 12, 30);
        set(37, 17, 38, 18, 255);
        let at = |m: &[u8], x: u32, y: u32| m[(y * w + x) as usize];
        let base = MaskOptions {
            fill_gaps: 0.0,
            ..MaskOptions::default()
        };
        // Only the largest part; its hole filled; the faint one not sure enough.
        let m = clean_mask(&raw, w, h, &base);
        assert_eq!(at(&m, 6, 6), 255, "the hole's filled");
        assert_eq!(at(&m, 30, 5), 0, "faint");
        assert_eq!(at(&m, 37, 17), 0, "a speck");
        assert_eq!(at(&m, 11, 5), 0, "the gap's there");
        // Gaps filled: the blocks are one.
        let m = clean_mask(
            &raw,
            w,
            h,
            &MaskOptions {
                fill_gaps: 2.0,
                ..base
            },
        );
        assert_eq!(at(&m, 11, 5), 255, "the gap's filled");
        assert_eq!(at(&m, 15, 5), 255);
        // Less sure: the faint block's there; all its parts kept, not specks.
        let m = clean_mask(
            &raw,
            w,
            h,
            &MaskOptions {
                strength: 10.0,
                keep_all: true,
                min_area: 50.0,
                ..base
            },
        );
        assert_eq!(at(&m, 30, 5), 255);
        assert_eq!(at(&m, 15, 5), 255);
        assert_eq!(at(&m, 37, 17), 0, "still a speck");
        let m = clean_mask(
            &raw,
            w,
            h,
            &MaskOptions {
                keep_all: true,
                min_area: 1.0,
                ..base
            },
        );
        assert_eq!(at(&m, 37, 17), 255, "kept");
    }
}
