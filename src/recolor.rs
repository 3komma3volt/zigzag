//! Recolor Artwork's color math for threads: the design's threads in rows,
//! one a thread, each with its new color; how a row's threads follow it (the
//! Method); a Global Adjust over them all; and every new color as a real
//! thread of the design's chart (Limit to Library).
//!
//! It follows VectorCraft's Recolor Artwork (`crates/color/src/recolor.rs`,
//! MIT OR Apache-2.0, itself after Illustrator's): its rows, Preserve White,
//! Black and Grays, the methods, Global Adjust's four amounts and order, and
//! its random generator. Where VectorCraft
//! works in HSB or CIELAB, hue and lightness here are OKLCH's, a perceptual
//! space, so a blue turned green doesn't jump in lightness; and the methods
//! for spot-color tints (Preserve Tints, Scale Tints) are left out: a thread
//! has no tints.
//!
//! The presets are ZigZag's own ([`Preset`]): Brother's Color Shuffling
//! deals schemes to choose from the way these fill the rows. A hue preset
//! turns only the rows of the main hue family (the one with the most
//! stitches), so blue petals can turn purple while yellow centres and green
//! leaves stay; the moods (Pastel, Vivid, Soft, Autumn) change every row.

/// A thread of the design.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thread {
    pub rgb: [u8; 3],
    /// How much of the design it sews (rows and the main family go by it).
    pub stitches: usize,
}

/// A neutral thread: white, black or a gray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Neutral {
    White,
    Black,
    Gray,
}

impl Neutral {
    pub fn of(c: [u8; 3]) -> Option<Self> {
        let [l, ch, _] = oklch(c);
        if ch >= NEUTRAL {
            None
        } else if l >= 0.93 {
            Some(Neutral::White)
        } else if l <= 0.25 {
            Some(Neutral::Black)
        } else {
            Some(Neutral::Gray)
        }
    }
}

/// Which neutrals stay as they are (White and Black by default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preserve {
    pub white: bool,
    pub black: bool,
    pub grays: bool,
}

impl Default for Preserve {
    fn default() -> Self {
        Self { white: true, black: true, grays: false }
    }
}

impl Preserve {
    /// Whether `c` stays as it is.
    pub fn keeps(&self, c: [u8; 3]) -> bool {
        match Neutral::of(c) {
            Some(Neutral::White) => self.white,
            Some(Neutral::Black) => self.black,
            Some(Neutral::Gray) => self.grays,
            None => false,
        }
    }
}

/// How the threads of a row take its new color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    /// Every thread becomes the new color.
    Exact,
    /// The thread of average lightness becomes the new color; lighter and
    /// darker ones stay as much lighter and darker.
    TintsShades,
    /// The most saturated thread becomes the new color; the others turn by
    /// the same hue and keep their lightness and chroma.
    #[default]
    HueShift,
}

impl Method {
    pub const ALL: [Method; 3] = [Method::Exact, Method::TintsShades, Method::HueShift];

    /// The thread of `row` the new color stands for: the most saturated for
    /// Hue Shift, the one of average lightness for Tints and Shades, else
    /// the darkest.
    pub fn key(self, row: &[[u8; 3]]) -> Option<[u8; 3]> {
        let lch: Vec<([u8; 3], [f64; 3])> = row.iter().map(|c| (*c, oklch(*c))).collect();
        let pick = |score: &dyn Fn(&[f64; 3]) -> f64| {
            lch.iter().min_by(|a, b| score(&a.1).total_cmp(&score(&b.1))).map(|x| x.0)
        };
        match self {
            Method::HueShift => pick(&|l| -l[1] * 1000.0 + l[0]),
            Method::TintsShades => {
                let mean = lch.iter().map(|x| x.1[0]).sum::<f64>() / lch.len().max(1) as f64;
                pick(&|l| (l[0] - mean).abs())
            }
            Method::Exact => pick(&|l| l[0] * 1000.0 - l[1]),
        }
    }

    /// What `c`, a thread of a row whose key thread is `key`, becomes when
    /// the row's new color is `to`.
    pub fn map(self, c: [u8; 3], key: [u8; 3], to: [u8; 3]) -> [u8; 3] {
        if c == key {
            return to;
        }
        let ([l, ch, h], [kl, kc, kh], [tl, tc, th]) = (oklch(c), oklch(key), oklch(to));
        match self {
            Method::Exact => to,
            Method::TintsShades => {
                let ratio = if kc > 1e-6 { (ch / kc).clamp(0.0, 2.0) } else { 1.0 };
                from_oklch([tl + (l - kl), tc * ratio, th])
            }
            Method::HueShift if ch < NEUTRAL => c,
            Method::HueShift => from_oklch([l, ch, h + (th - kh)]),
        }
    }
}

/// Global Adjust: the same change to every new color, by four amounts from
/// -1 to 1, where 0 changes nothing. In VectorCraft's order: Saturation
/// multiplies HSB saturation by 1 + it; Brightness moves HSB brightness that
/// share of the way to its top or to black; Temperature adds 0.2 × it to red
/// and takes as much from blue; Luminosity moves lightness (OKLab's, its
/// hue kept) that share of the way to white or to black.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlobalAdjust {
    pub saturation: f32,
    pub brightness: f32,
    pub temperature: f32,
    pub luminosity: f32,
}

impl GlobalAdjust {
    pub fn is_identity(&self) -> bool {
        self.amounts().iter().all(|v| *v == 0.0)
    }

    fn amounts(&self) -> [f64; 4] {
        [self.saturation, self.brightness, self.temperature, self.luminosity]
            .map(|v| if v.is_finite() { v.clamp(-1.0, 1.0) as f64 } else { 0.0 })
    }

    pub fn apply(&self, c: [u8; 3]) -> [u8; 3] {
        let [sat, bri, temp, lum] = self.amounts();
        if [sat, bri, temp, lum].iter().all(|v| *v == 0.0) {
            return c;
        }
        let toward = |v: f64, a: f64, top: f64| if a >= 0.0 { v + (top - v) * a } else { v * (1.0 + a) };
        let mut rgb = c.map(|u| u as f64 / 255.0);
        if sat != 0.0 || bri != 0.0 {
            let [h, s, v] = to_hsb(rgb);
            rgb = from_hsb([h, (s * (1.0 + sat)).clamp(0.0, 1.0), toward(v, bri, 1.0)]);
        }
        if temp != 0.0 {
            rgb = [(rgb[0] + 0.2 * temp).clamp(0.0, 1.0), rgb[1], (rgb[2] - 0.2 * temp).clamp(0.0, 1.0)];
        }
        let out = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        if lum == 0.0 {
            return out;
        }
        let [l, ch, h] = oklch(out);
        from_oklch([toward(l, lum, 1.0), ch, h])
    }
}

pub(crate) fn to_hsb([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let h = if d <= 0.0 {
        0.0
    } else if hi == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, if hi > 0.0 { d / hi } else { 0.0 }, hi]
}

pub(crate) fn from_hsb([h, s, v]: [f64; 3]) -> [f64; 3] {
    let c = v * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

/// A row: threads of similar color (indices into the design's threads), and
/// its new color. `to: None` leaves the row's threads as they are (only the
/// Global Adjust changes them); an excluded row stays whatever else changes;
/// a pinned row keeps the exact chart spool the user picked without Global
/// Adjust or re-snapping altering it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub threads: Vec<usize>,
    pub to: Option<[u8; 3]>,
    pub excluded: bool,
    pub pinned: bool,
}

/// The threads in rows, one a thread, in sewing order (VectorCraft's
/// Auto). Threads that `preserve` keeps are in no row.
pub fn rows(threads: &[Thread], preserve: Preserve) -> Vec<Row> {
    (0..threads.len())
        .filter(|&i| !preserve.keeps(threads[i].rgb))
        .map(|i| Row { threads: vec![i], to: None, excluded: false, pinned: false })
        .collect()
}

/// The key thread of `row` under `method`.
pub fn row_key(threads: &[Thread], row: &Row, method: Method) -> Option<[u8; 3]> {
    let colors: Vec<[u8; 3]> = row.threads.iter().map(|&i| threads[i].rgb).collect();
    method.key(&colors)
}

/// What each thread becomes (`None`: it stays), before it's a thread of a
/// chart: each row's threads take its new color by `method`, then the
/// Global Adjust. Excluded rows, and threads in no row, stay.
pub fn assign(threads: &[Thread], rows: &[Row], method: Method, adjust: GlobalAdjust) -> Vec<Option<[u8; 3]>> {
    let mut out = vec![None; threads.len()];
    for row in rows.iter().filter(|r| !r.excluded) {
        let key = row_key(threads, row, method);
        for &i in &row.threads {
            let c = threads[i].rgb;
            let new = if row.pinned
                && let Some(to) = row.to
            {
                to
            } else {
                let base = match (row.to, key) {
                    (Some(to), Some(key)) => method.map(c, key, to),
                    _ => c,
                };
                adjust.apply(base)
            };
            if new != c {
                out[i] = Some(new);
            }
        }
    }
    out
}

/// A ready-made scheme that fills the rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Preset {
    /// The main family turned to this OKLCH hue (degrees).
    Hue(f64),
    /// Every row lighter and softer.
    Pastel,
    /// Every row more saturated.
    Vivid,
    /// Every row quieter.
    Soft,
    /// Every row into rust, orange, gold and olive.
    Autumn,
}

/// The presets for `threads`: a hue for each named one not within 30° of
/// the main family's, then the moods.
pub fn presets(threads: &[Thread]) -> Vec<Preset> {
    let mut out: Vec<Preset> = match main_family(threads) {
        Some((_, now)) => HUES.iter().map(|h| h.1).filter(|&h| hue_gap(h, now) >= 30.0).map(Preset::Hue).collect(),
        None => Vec::new(),
    };
    out.extend([Preset::Pastel, Preset::Vivid, Preset::Soft, Preset::Autumn]);
    out
}

/// `rows` filled by `preset` (their counts and exclusions kept): their new
/// colors, the method and the Global Adjust that make it. Rows the preset
/// doesn't change are left with no new color.
pub fn fill(threads: &[Thread], rows: &mut [Row], preset: Preset) -> (Method, GlobalAdjust) {
    let method = Method::HueShift;
    for r in rows.iter_mut() {
        r.to = None;
        r.pinned = false;
    }
    let fam = families(threads);
    let key = |r: &Row| row_key(threads, r, method);
    let key_family = |r: &Row| key(r).and_then(|k| r.threads.iter().find(|&&i| threads[i].rgb == k)).and_then(|&i| fam[i]);
    match preset {
        Preset::Hue(target) => {
            if let Some((main, _)) = main_family(threads) {
                for r in rows.iter_mut() {
                    if key_family(r) == Some(main)
                        && let Some(k) = key(r)
                    {
                        let [l, c, _] = oklch(k);
                        r.to = Some(from_oklch([l, c, target]));
                    }
                }
            }
            (method, GlobalAdjust::default())
        }
        Preset::Pastel => (method, GlobalAdjust { saturation: -0.5, luminosity: 0.55, ..Default::default() }),
        Preset::Vivid => (method, GlobalAdjust { saturation: 0.5, ..Default::default() }),
        Preset::Soft => (method, GlobalAdjust { saturation: -0.45, luminosity: 0.1, ..Default::default() }),
        Preset::Autumn => {
            // Families in hue order spread from rust to olive, each keeping
            // half its spread of hues.
            let count = fam.iter().flatten().max().map_or(0, |m| m + 1);
            let mut order: Vec<(usize, f64)> = (0..count).map(|f| (f, family_hue(threads, &fam, f))).collect();
            order.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (rank, &(f, mean)) in order.iter().enumerate() {
                let to = if count > 1 { 35.0 + 80.0 * rank as f64 / (count - 1) as f64 } else { 55.0 };
                for r in rows.iter_mut() {
                    if key_family(r) == Some(f)
                        && let Some(c) = key(r)
                    {
                        let [l, ch, h] = oklch(c);
                        let off = ((h - mean + 540.0).rem_euclid(360.0) - 180.0) * 0.5;
                        r.to = Some(from_oklch([l * 0.95, ch * 0.9, to + off]));
                    }
                }
            }
            (method, GlobalAdjust { temperature: 0.1, ..Default::default() })
        }
    }
}

/// Shuffle: a hue for the main family at random (the same for a seed), not
/// within 30° of the one it has.
pub fn shuffle_hue(threads: &[Thread], seed: u64) -> Option<f64> {
    let (_, now) = main_family(threads)?;
    let mut rng = Rng::new(seed);
    (0..64).map(|_| rng.range(0.0, 360.0)).find(|&h| hue_gap(h, now) >= 30.0)
}

/// A small deterministic generator (xorshift64*) for Shuffle, VectorCraft's.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in `lo..hi`.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next_u64() >> 40) as f64 / (1u64 << 24) as f64)
    }
    /// Shuffle `v` in place (Fisher–Yates).
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next_u64() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

/// Threads with less chroma than this are white, black or a gray.
const NEUTRAL: f64 = 0.035;

/// A gap in hue this wide (degrees) starts another family.
const FAMILY_GAP: f64 = 35.0;

/// The hues a hue variation offers, named: OKLCH hues of a clear red,
/// orange… (the names are the studio's to translate).
pub const HUES: [(&str, f64); 8] = [
    ("Red", 27.0),
    ("Orange", 58.0),
    ("Yellow", 100.0),
    ("Green", 145.0),
    ("Teal", 195.0),
    ("Blue", 258.0),
    ("Purple", 305.0),
    ("Pink", 350.0),
];

/// The name of the hue nearest `h`.
pub fn hue_name(h: f64) -> &'static str {
    HUES.iter()
        .min_by(|a, b| hue_gap(a.1, h).total_cmp(&hue_gap(b.1, h)))
        .map_or("Red", |x| x.0)
}

/// How far apart two hues are on the wheel (0..=180).
pub fn hue_gap(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn lin(u: u8) -> f64 {
    let c = u as f64 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn gamma(c: f64) -> f64 {
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB to OKLab (Björn Ottosson's).
pub fn oklab(c: [u8; 3]) -> [f64; 3] {
    let (r, g, b) = (lin(c[0]), lin(c[1]), lin(c[2]));
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

/// OKLab to linear sRGB (out of 0..1 when out of gamut).
fn oklab_to_linear([l, a, b]: [f64; 3]) -> [f64; 3] {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
    ]
}

/// sRGB to OKLCH: lightness 0..1, chroma, hue in degrees.
pub fn oklch(c: [u8; 3]) -> [f64; 3] {
    let [l, a, b] = oklab(c);
    [l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// OKLCH to sRGB. Out of gamut, chroma comes down until it fits (as CSS
/// Color 4 maps a color into gamut): lightness and hue are kept.
pub fn from_oklch([l, c, h]: [f64; 3]) -> [u8; 3] {
    let l = l.clamp(0.0, 1.0);
    let (sin, cos) = h.to_radians().sin_cos();
    let at = |c: f64| oklab_to_linear([l, c * cos, c * sin]);
    let fits = |v: [f64; 3]| v.iter().all(|x| (-1e-4..=1.0 + 1e-4).contains(x));
    let mut v = at(c.max(0.0));
    if !fits(v) {
        let (mut lo, mut hi) = (0.0, c.max(0.0));
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if fits(at(mid)) { lo = mid } else { hi = mid }
        }
        v = at(lo);
    }
    v.map(|x| (gamma(x.clamp(0.0, 1.0)) * 255.0).round() as u8)
}

/// Each thread's family (`None`: white, black or a gray). Families are runs
/// of hues around the wheel with no gap wider than [`FAMILY_GAP`].
pub fn families(threads: &[Thread]) -> Vec<Option<usize>> {
    let lch: Vec<[f64; 3]> = threads.iter().map(|t| oklch(t.rgb)).collect();
    let mut hued: Vec<usize> = (0..threads.len()).filter(|&i| lch[i][1] >= NEUTRAL).collect();
    let mut out = vec![None; threads.len()];
    if hued.is_empty() {
        return out;
    }
    hued.sort_by(|&a, &b| lch[a][2].total_cmp(&lch[b][2]));
    // Start after the widest gap, so no family is split where the wheel wraps.
    let n = hued.len();
    let gap = |k: usize| (lch[hued[(k + 1) % n]][2] - lch[hued[k]][2]).rem_euclid(360.0);
    let widest = (0..n).max_by(|&a, &b| gap(a).total_cmp(&gap(b))).unwrap_or(0);
    let mut family = 0;
    for step in 0..n {
        let k = (widest + 1 + step) % n;
        if step > 0 && gap((k + n - 1) % n) > FAMILY_GAP {
            family += 1;
        }
        out[hued[k]] = Some(family);
    }
    out
}

/// The family with the most stitches, and its stitch-weighted hue.
pub fn main_family(threads: &[Thread]) -> Option<(usize, f64)> {
    let fam = families(threads);
    let count = fam.iter().flatten().max().map_or(0, |m| m + 1);
    let weight = |f: usize| -> usize {
        threads.iter().zip(&fam).filter(|(_, g)| **g == Some(f)).map(|(t, _)| t.stitches.max(1)).sum()
    };
    let main = (0..count).max_by_key(|&f| weight(f))?;
    Some((main, family_hue(threads, &fam, main)))
}

/// A family's hue: the stitch-weighted circular mean.
fn family_hue(threads: &[Thread], fam: &[Option<usize>], f: usize) -> f64 {
    let (mut x, mut y) = (0.0, 0.0);
    for (t, g) in threads.iter().zip(fam) {
        if *g == Some(f) {
            let [_, c, h] = oklch(t.rgb);
            let w = t.stitches.max(1) as f64 * c;
            x += w * h.to_radians().cos();
            y += w * h.to_radians().sin();
        }
    }
    y.atan2(x).to_degrees().rem_euclid(360.0)
}

/// The new colors as threads of a chart. `nearest(c)` lists the chart's
/// threads nearest `c`, nearest first (a few are enough). Each new color
/// takes the nearest of them that isn't a thread the design keeps or
/// another new one, and that keeps its family's lightness order (darker
/// stays darker); where none does, the nearest. Threads that stay, stay.
pub fn snap(
    threads: &[Thread],
    new: &[Option<[u8; 3]>],
    nearest: &dyn Fn([u8; 3]) -> Vec<[u8; 3]>,
) -> Vec<[u8; 3]> {
    snap_pinned(threads, new, &[], nearest)
}

/// Like [`snap`], except threads marked `pinned[i] == true` keep their exact
/// requested spool color without re-snapping or lightness-floor reassignment.
pub fn snap_pinned(
    threads: &[Thread],
    new: &[Option<[u8; 3]>],
    pinned: &[bool],
    nearest: &dyn Fn([u8; 3]) -> Vec<[u8; 3]>,
) -> Vec<[u8; 3]> {
    let mut out: Vec<[u8; 3]> = threads.iter().map(|t| t.rgb).collect();
    let mut used: Vec<[u8; 3]> = Vec::new();
    for (i, t) in threads.iter().enumerate() {
        match new.get(i).copied().flatten() {
            None => used.push(t.rgb),
            Some(want) if pinned.get(i).copied().unwrap_or(false) => {
                out[i] = want;
                used.push(want);
            }
            Some(_) => {}
        }
    }
    let fam = families(threads);
    let l = |c: [u8; 3]| oklab(c)[0];
    // Each family's moved (unpinned) threads, darkest first.
    let mut moved: Vec<usize> = (0..threads.len())
        .filter(|&i| {
            new.get(i).copied().flatten().is_some() && !pinned.get(i).copied().unwrap_or(false)
        })
        .collect();
    moved.sort_by(|&a, &b| fam[a].cmp(&fam[b]).then(l(threads[a].rgb).total_cmp(&l(threads[b].rgb))));
    let mut prev: Option<(Option<usize>, f64, f64)> = None; // (family, old L, new L)
    for i in moved {
        let Some(want) = new.get(i).copied().flatten() else { continue };
        let options = nearest(want);
        let old_l = l(threads[i].rgb);
        let floor = match prev {
            Some((f, pl, nl)) if f == fam[i] && old_l > pl + 1e-6 => Some(nl),
            _ => None,
        };
        let free = |c: &&[u8; 3]| !used.contains(c);
        let pick = options
            .iter()
            .filter(free)
            .find(|c| floor.is_none_or(|nl| l(**c) > nl))
            .or_else(|| options.iter().find(free))
            .or(options.first())
            .copied()
            .unwrap_or(want);
        out[i] = pick;
        used.push(pick);
        prev = Some((fam[i], old_l, l(pick)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(rgb: [u8; 3], stitches: usize) -> Thread {
        Thread { rgb, stitches }
    }

    #[test]
    fn oklch_round_trips_in_gamut() {
        for c in [[0, 0, 0], [255, 255, 255], [200, 40, 30], [20, 90, 200], [250, 220, 40], [33, 140, 60]] {
            let back = from_oklch(oklch(c));
            for k in 0..3 {
                assert!((back[k] as i32 - c[k] as i32).abs() <= 1, "{c:?} → {back:?}");
            }
        }
    }

    /// A blue flower: three blues for the petals (most stitches), a yellow
    /// centre, two greens for the leaves, a black outline, a white highlight.
    fn flower() -> Vec<Thread> {
        vec![
            t([20, 40, 120], 4000),   // dark blue
            t([40, 90, 200], 6000),   // blue
            t([140, 180, 240], 2000), // light blue
            t([245, 200, 30], 900),   // yellow centre
            t([30, 110, 40], 1500),   // dark leaf
            t([90, 170, 70], 1200),   // leaf
            t([0, 0, 0], 800),        // outline
            t([255, 255, 255], 100),  // highlight
        ]
    }

    #[test]
    fn families_are_found_and_neutrals_left_out() {
        let f = families(&flower());
        assert_eq!(f[0], f[1]);
        assert_eq!(f[1], f[2]);
        assert_eq!(f[4], f[5]);
        assert_ne!(f[0], f[3]);
        assert_ne!(f[0], f[4]);
        assert_ne!(f[3], f[4]);
        assert_eq!((f[6], f[7]), (None, None));
    }

    #[test]
    fn a_row_a_thread_white_and_black_kept_out() {
        let r = rows(&flower(), Preserve::default());
        let groups: Vec<Vec<usize>> = r.iter().map(|r| r.threads.clone()).collect();
        assert_eq!(groups, (0..6).map(|i| vec![i]).collect::<Vec<_>>());
        let none = Preserve { white: false, black: false, grays: false };
        assert_eq!(rows(&flower(), none).len(), 8);
    }

    #[test]
    fn a_hue_preset_turns_the_main_family_only_keeping_its_shading() {
        let threads = flower();
        let mut r = rows(&threads, Preserve::default());
        let (method, adjust) = fill(&threads, &mut r, Preset::Hue(305.0));
        let new = assign(&threads, &r, method, adjust);
        let petals: Vec<[u8; 3]> = (0..3).map(|i| new[i].unwrap()).collect();
        for c in &petals {
            assert_eq!(hue_name(oklch(*c)[2]), "Purple", "{c:?}");
        }
        let l: Vec<f64> = petals.iter().map(|c| oklch(*c)[0]).collect();
        assert!(l[0] < l[1] && l[1] < l[2], "{l:?}");
        for i in 0..3 {
            assert!((l[i] - oklch(threads[i].rgb)[0]).abs() < 0.02, "lightness kept");
        }
        assert!(new[3..].iter().all(|n| n.is_none()), "centre, leaves, black and white stay");
    }

    #[test]
    fn an_excluded_row_stays() {
        let threads = flower();
        let mut r = rows(&threads, Preserve::default());
        for k in 0..3 {
            r[k].excluded = true;
        }
        for p in [Preset::Hue(145.0), Preset::Pastel, Preset::Autumn] {
            let (m, a) = fill(&threads, &mut r, p);
            let new = assign(&threads, &r, m, a);
            assert!(new[..3].iter().all(|n| n.is_none()), "{p:?}");
            assert!(new[6].is_none() && new[7].is_none(), "white and black stay in {p:?}");
        }
    }

    #[test]
    fn moods_change_every_row_and_keep_lightness_order() {
        let threads = flower();
        for p in [Preset::Pastel, Preset::Vivid, Preset::Soft, Preset::Autumn] {
            let mut r = rows(&threads, Preserve::default());
            let (m, a) = fill(&threads, &mut r, p);
            let new = assign(&threads, &r, m, a);
            assert!(new[..6].iter().all(|n| n.is_some()), "{p:?}");
            let l: Vec<f64> = (0..3).map(|i| oklch(new[i].unwrap())[0]).collect();
            assert!(l[0] < l[1] && l[1] < l[2], "{p:?}: {l:?}");
        }
    }

    #[test]
    fn methods_follow_the_key_thread() {
        let row = [[20, 40, 120], [40, 90, 200], [140, 180, 240]];
        assert_eq!(Method::HueShift.key(&row), Some([40, 90, 200]), "most saturated");
        assert_eq!(Method::Exact.key(&row), Some([20, 40, 120]), "darkest");
        let to = [200, 40, 40];
        assert_eq!(Method::Exact.map(row[2], row[0], to), to);
        // Tints and Shades: the lighter thread stays lighter than the new color.
        let key = Method::TintsShades.key(&row).unwrap();
        let light = Method::TintsShades.map(row[2], key, to);
        assert!(oklch(light)[0] > oklch(to)[0]);
        // Hue Shift leaves a gray alone.
        assert_eq!(Method::HueShift.map([128, 128, 128], row[1], to), [128, 128, 128]);
    }

    #[test]
    fn global_adjust_is_nothing_at_zero_and_lightens_by_luminosity() {
        let c = [40, 90, 200];
        assert_eq!(GlobalAdjust::default().apply(c), c);
        let lighter = GlobalAdjust { luminosity: 0.5, ..Default::default() }.apply(c);
        assert!(oklch(lighter)[0] > oklch(c)[0] + 0.1);
        let gray = GlobalAdjust { saturation: -1.0, ..Default::default() }.apply(c);
        assert_eq!(Neutral::of(gray), Some(Neutral::Gray));
        let warm = GlobalAdjust { temperature: 0.5, ..Default::default() }.apply(c);
        assert!(warm[0] > c[0] && warm[2] < c[2]);
    }

    #[test]
    fn shuffle_deals_a_hue_away_from_the_one_it_has() {
        let threads = flower();
        let h = shuffle_hue(&threads, 3).unwrap();
        assert!(hue_gap(h, 258.0) >= 25.0, "{h}");
        assert_eq!(shuffle_hue(&threads, 3), Some(h));
        assert_ne!(shuffle_hue(&threads, 4), Some(h));
    }

    #[test]
    fn presets_leave_out_the_hue_it_has() {
        let p = presets(&flower());
        assert!(!p.contains(&Preset::Hue(258.0)));
        assert!(p.contains(&Preset::Hue(305.0)) && p.contains(&Preset::Autumn));
    }

    #[test]
    fn snapping_keeps_threads_apart_and_in_lightness_order() {
        let threads = vec![t([20, 40, 120], 10), t([30, 50, 140], 10), t([245, 200, 30], 5)];
        let new = vec![Some([60, 20, 110]), Some([70, 30, 130]), None];
        let chart = |_c: [u8; 3]| vec![[64, 24, 116], [40, 10, 80], [90, 50, 150]];
        let out = snap(&threads, &new, &chart);
        assert_eq!(out[0], [64, 24, 116]);
        assert_eq!(out[1], [90, 50, 150], "not the same spool, and lighter");
        assert_eq!(out[2], [245, 200, 30], "kept");
        let new = vec![Some([245, 200, 30]), None, None];
        let chart = |_c: [u8; 3]| vec![[30, 50, 140], [250, 205, 35]];
        assert_eq!(snap(&threads, &new, &chart)[0], [250, 205, 35]);
    }

    #[test]
    fn pinned_row_keeps_exact_spool_through_adjust_and_snap() {
        let threads = vec![t([20, 40, 120], 10), t([30, 50, 140], 10)];
        let mut r = rows(&threads, Preserve::default());
        let picked = [12, 34, 56];
        r[0].to = Some(picked);
        r[0].pinned = true;
        let adjust = GlobalAdjust { saturation: 0.5, luminosity: 0.4, ..Default::default() };
        let assigned = assign(&threads, &r, Method::HueShift, adjust);
        assert_eq!(assigned[0], Some(picked), "pinned row skips GlobalAdjust");
        let chart = |_c: [u8; 3]| vec![[200, 200, 200], [180, 180, 180]];
        let snapped = snap_pinned(&threads, &assigned, &[true, false], &chart);
        assert_eq!(snapped[0], picked, "pinned row keeps exact chosen spool");
        assert_eq!(from_oklch([f64::NAN, 0.1, 30.0]), [0, 0, 0]);
    }
}
