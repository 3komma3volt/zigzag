//! Thread charts we have real data for (the makers' own, and the thread
//! library's lines), the ones shown (My Charts), and finding a thread in
//! them by color.

pub use crate::formats::charts::brother_number;
use crate::formats::charts::BROTHER_NUMBERS;
use crate::formats::jef_data::JEF_PALETTE;
use crate::formats::pec_data::PEC_PALETTE;
use crate::formats::thread_library;
#[allow(unused_imports)]
use crate::{i18n::tr, tr};

/// Thread charts we have real data for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Brand {
    #[default]
    Brother,
    Janome,
    /// Madeira Polyneon 40 (see `crate::formats::madeira_data`).
    Madeira,
    /// A line in `crate::formats::thread_library` (Marathon Rayon, Isacord
    /// Polyester…), by its place there.
    Line(u8),
}

impl Brand {
    /// Every chart as a static slice, built once.
    pub fn all_slice() -> &'static [Brand] {
        use std::sync::OnceLock;
        static ALL: OnceLock<Vec<Brand>> = OnceLock::new();
        ALL.get_or_init(|| {
            let n = thread_library::lines().len();
            [Brand::Brother, Brand::Janome, Brand::Madeira]
                .into_iter()
                .chain((0..n).map(|i| Brand::Line(i as u8)))
                .collect()
        })
    }

    /// Every chart: the three from the makers' own data, then the library's
    /// lines, by maker.
    pub fn all() -> Vec<Brand> {
        Self::all_slice().to_vec()
    }

    /// The charts shown: those ticked in Settings › Threads (My Charts),
    /// or every chart when none is. Menus, search, matches and names keep
    /// to these.
    pub fn shown() -> Vec<Brand> {
        SHOWN.with(|s| s.borrow().clone()).unwrap_or_else(Brand::all)
    }

    /// Current generation of `My Charts` (for invalidating per-thread caches).
    pub fn shown_generation() -> u64 {
        SHOWN_GEN.with(std::cell::Cell::get)
    }

    /// Whether this chart is one of those shown.
    pub fn is_shown(self) -> bool {
        SHOWN.with(|s| s.borrow().as_ref().is_none_or(|v| v.contains(&self)))
    }

    fn line(self) -> Option<&'static thread_library::Line> {
        match self {
            Brand::Line(i) => thread_library::lines().get(i as usize),
            _ => None,
        }
    }

    /// The maker, as threads are named ("Brother 900"); a library line by
    /// maker and line ("Sulky Rayon 1001": Sulky's lines share numbers).
    pub fn label(self) -> &'static str {
        match self {
            Brand::Brother => "Brother",
            Brand::Janome => "Janome",
            Brand::Madeira => "Madeira",
            Brand::Line(_) => self.line().map_or("", |l| l.title),
        }
    }

    /// The chart, as its whole range is named ("Madeira Polyneon Colors").
    pub fn chart_name(self) -> &'static str {
        match self {
            Brand::Madeira => "Madeira Polyneon",
            b => b.label(),
        }
    }

    /// As settings and agents name it.
    pub fn id(self) -> &'static str {
        match self {
            Brand::Brother => "brother",
            Brand::Janome => "janome",
            Brand::Madeira => "madeira",
            Brand::Line(_) => self.line().map_or("", |l| l.id),
        }
    }

    pub fn from_id(s: &str) -> Option<Brand> {
        Brand::all_slice().iter().copied().find(|b| b.id() == s)
    }

    /// For the printed worksheet.
    pub fn worksheet_chart(self) -> crate::formats::worksheet::Chart {
        use crate::formats::worksheet::Chart;
        match self {
            Brand::Brother => Chart::Brother,
            Brand::Janome => Chart::Janome,
            Brand::Madeira => Chart::Madeira,
            Brand::Line(i) => Chart::Line(i),
        }
    }
}

thread_local! {
    /// My Charts (Settings › Threads): `None` shows every chart.
    static SHOWN: std::cell::RefCell<Option<Vec<Brand>>> = const { std::cell::RefCell::new(None) };
    static SHOWN_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Show only these charts (`set_shown(&[])`: every chart).
pub fn set_shown(charts: &[Brand]) {
    let v = (!charts.is_empty()).then(|| charts.to_vec());
    SHOWN.with(|s| *s.borrow_mut() = v);
    SHOWN_GEN.with(|g| g.set(g.get().wrapping_add(1)));
}

/// My Charts as settings keep them: their ids.
pub fn charts_to_json(charts: &[Brand]) -> serde_json::Value {
    charts.iter().map(|b| b.id()).collect::<Vec<_>>().into()
}

/// My Charts from their ids (one not known here is left out).
pub fn charts_from_json(v: &serde_json::Value) -> Vec<Brand> {
    let mut out: Vec<Brand> = Vec::new();
    for b in v.as_array().into_iter().flatten().filter_map(|id| id.as_str().and_then(Brand::from_id)) {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// A chart's threads: (color, name, catalog number if known).
pub fn chart(b: Brand) -> Vec<([u8; 3], &'static str, Option<&'static str>)> {
    match b {
        Brand::Brother => PEC_PALETTE
            .iter()
            .skip(1)
            .map(|&(r, g, bl, n)| ([r, g, bl], n, brother_number([r, g, bl])))
            .collect(),
        Brand::Janome => JEF_PALETTE
            .iter()
            .skip(1)
            .map(|&(r, g, bl, n, k)| ([r, g, bl], n, Some(k)))
            .collect(),
        // (Madeira's card names no colors: another chart's names, where it
        // shows the number alike; else the line.)
        Brand::Madeira => crate::formats::madeira_data::MADEIRA_POLYNEON
            .iter()
            .map(|&(r, g, bl, k)| {
                let name = thread_library::madeira_polyneon_name(k).unwrap_or("Polyneon");
                ([r, g, bl], name, Some(k))
            })
            .collect(),
        Brand::Line(_) => b
            .line()
            .map(|l| l.threads.iter().map(|t| (t.rgb, t.name, Some(t.number))).collect())
            .unwrap_or_default(),
    }
}

/// Brother Embroidery thread names by number, as Brother prints them
/// (Brother's "Thread Color List (BROTHER EMBROIDERY)" for Artspira).
const BROTHER_NAMES: [(&str, &str); 61] = [
    ("001", "White"),
    ("005", "Silver"),
    ("007", "Prussian Blue"),
    ("010", "Cream Brown"),
    ("017", "Light Blue"),
    ("019", "Sky Blue"),
    ("027", "Fresh Green"),
    ("030", "Vermilion"),
    ("058", "Dark Brown"),
    ("070", "Cornflower Blue"),
    ("079", "Salmon Pink"),
    ("085", "Pink"),
    ("086", "Deep Rose"),
    ("107", "Dark Fuchsia"),
    ("124", "Flesh Pink"),
    ("126", "Pumpkin"),
    ("202", "Lemon Yellow"),
    ("205", "Yellow"),
    ("206", "Harvest Gold"),
    ("208", "Orange"),
    ("209", "Tangerine"),
    ("214", "Deep Gold"),
    ("307", "Linen"),
    ("323", "Light Brown"),
    ("328", "Brass"),
    ("330", "Russet Brown"),
    ("333", "Amber Red"),
    ("337", "Reddish Brown"),
    ("339", "Clay Brown"),
    ("348", "Khaki"),
    ("399", "Warm Gray"),
    ("405", "Blue"),
    ("406", "Ultra Marine"),
    ("415", "Peacock Blue"),
    ("420", "Electric Blue"),
    ("502", "Mint Green"),
    ("507", "Emerald Green"),
    ("509", "Leaf Green"),
    ("513", "Lime Green"),
    ("515", "Moss Green"),
    ("517", "Dark Olive"),
    ("519", "Olive Green"),
    ("534", "Teal Green"),
    ("542", "Seacrest"),
    ("607", "Wisteria Violet"),
    ("612", "Lilac"),
    ("613", "Violet"),
    ("614", "Purple"),
    ("620", "Magenta"),
    ("704", "Pewter"),
    ("707", "Dark Gray"),
    ("800", "Red"),
    ("804", "Lavender"),
    ("807", "Carmine"),
    ("808", "Deep Green"),
    ("810", "Light Lilac"),
    ("812", "Cream Yellow"),
    ("817", "Gray"),
    ("843", "Beige"),
    ("869", "Royal Purple"),
    ("900", "Black"),
];

/// A Brother Embroidery thread by number: its color and name.
pub fn brother_thread(number: &str) -> Option<([u8; 3], &'static str)> {
    let c = BROTHER_NUMBERS.iter().find(|(_, n)| *n == number)?.0;
    let name = BROTHER_NAMES.iter().find(|(n, _)| *n == number)?.1;
    Some((c, name))
}

/// The Brother Embroidery thread that is exactly this color, if any:
/// (name, number).
pub fn brother_exact(c: [u8; 3]) -> Option<(&'static str, &'static str)> {
    let n = BROTHER_NUMBERS.iter().find(|(k, _)| *k == c)?.1;
    Some((brother_thread(n)?.1, n))
}

/// The thread a color is, to name it: the one it is exactly, in the chart
/// in use (`b`) or another chart shown (a Brother color stays Brother's
/// when Madeira's chart is in use); else the nearest in the chart in use.
/// Its chart, name and number.
pub fn named(b: Brand, c: [u8; 3]) -> (Brand, &'static str, Option<&'static str>) {
    type Found = (Brand, &'static str, Option<&'static str>);
    const MAX_MEMO: usize = 4096;
    thread_local! {
        static MEMO: std::cell::RefCell<(u64, std::collections::HashMap<(Brand, [u8; 3]), Found>)> =
            Default::default();
    }
    let generation = Brand::shown_generation();
    if let Some(f) = MEMO.with(|m| {
        let m = m.borrow();
        (m.0 == generation).then(|| m.1.get(&(b, c)).copied()).flatten()
    }) {
        return f;
    }
    let found = if let Some(t) = exact(b, c) {
        (b, t.1, t.2)
    } else {
        SHOWN.with(|s| {
            let borrow = s.borrow();
            let list: &[Brand] = match borrow.as_deref() {
                Some(v) => v,
                None => Brand::all_slice(),
            };
            list.iter()
                .copied()
                .filter(|&x| x != b)
                .find_map(|chart_b| exact(chart_b, c).map(|t| (chart_b, t.1, t.2)))
        })
        .unwrap_or_else(|| {
            let (_, n, k) = nearest(b, c);
            (b, n, k)
        })
    };
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.0 != generation || m.1.len() >= MAX_MEMO {
            m.1.clear();
            m.0 = generation;
        }
        m.1.insert((b, c), found);
    });
    found
}

/// A chart's threads with precomputed CIELAB values, built once and reused.
pub type LabThread = ([u8; 3], [f64; 3], &'static str, Option<&'static str>);

/// Precomputed threads with CIELAB for chart `b` (built once).
pub fn chart_lab(b: Brand) -> &'static [LabThread] {
    use std::sync::OnceLock;
    static BUILTIN: OnceLock<[Vec<LabThread>; 3]> = OnceLock::new();
    static LINES: OnceLock<Vec<Vec<LabThread>>> = OnceLock::new();
    match b {
        Brand::Brother | Brand::Janome | Brand::Madeira => {
            let all = BUILTIN.get_or_init(|| {
                [Brand::Brother, Brand::Janome, Brand::Madeira].map(|br| {
                    chart(br)
                        .into_iter()
                        .map(|(rgb, name, num)| (rgb, crate::formats::rgb_to_lab(rgb), name, num))
                        .collect()
                })
            });
            match b {
                Brand::Brother => &all[0],
                Brand::Janome => &all[1],
                Brand::Madeira => &all[2],
                _ => unreachable!(),
            }
        }
        Brand::Line(i) => {
            let all = LINES.get_or_init(|| {
                thread_library::lines()
                    .iter()
                    .map(|l| {
                        l.threads
                            .iter()
                            .map(|t| (t.rgb, t.lab, t.name, Some(t.number)))
                            .collect()
                    })
                    .collect()
            });
            all.get(i as usize).map(Vec::as_slice).unwrap_or(&[])
        }
    }
}

/// The thread in chart `b` that is color `c` exactly, if one is.
pub fn exact(b: Brand, c: [u8; 3]) -> Option<([u8; 3], &'static str, Option<&'static str>)> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static INDEX: OnceLock<HashMap<(Brand, [u8; 3]), (&'static str, Option<&'static str>)>> =
        OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        for br in Brand::all() {
            for &(rgb, _, name, num) in chart_lab(br) {
                map.entry((br, rgb)).or_insert((name, num));
            }
        }
        map
    });
    index.get(&(b, c)).map(|&(name, num)| (c, name, num))
}

/// The `n` nearest threads in chart `b` to color `c`, nearest first, with ΔE.
pub fn nearest_n(
    b: Brand,
    c: [u8; 3],
    n: usize,
) -> Vec<(([u8; 3], &'static str, Option<&'static str>), f64)> {
    if n == 0 {
        return Vec::new();
    }
    let target = crate::formats::rgb_to_lab(c);
    let mut all: Vec<(([u8; 3], &'static str, Option<&'static str>), f64)> = chart_lab(b)
        .iter()
        .map(|&(rgb, lab, name, num)| ((rgb, name, num), crate::formats::delta_e2000(target, lab)))
        .collect();
    if all.len() > n {
        all.select_nth_unstable_by(n - 1, |a, b| a.1.total_cmp(&b.1));
        all.truncate(n);
    }
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    all
}

/// Nearest thread in a chart.
pub fn nearest(b: Brand, c: [u8; 3]) -> ([u8; 3], &'static str, Option<&'static str>) {
    type Found = ([u8; 3], &'static str, Option<&'static str>);
    const MAX_MEMO: usize = 4096;
    thread_local! {
        // Asked for every block every frame (the lists): remembered.
        static MEMO: std::cell::RefCell<std::collections::HashMap<(Brand, [u8; 3]), Found>> =
            Default::default();
    }
    if let Some(f) = MEMO.with(|m| m.borrow().get(&(b, c)).copied()) {
        return f;
    }
    let target = crate::formats::rgb_to_lab(c);
    let found = chart_lab(b)
        .iter()
        .map(|&(rgb, lab, name, num)| ((rgb, name, num), crate::formats::delta_e2000(target, lab)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("charts aren't empty")
        .0;
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= MAX_MEMO {
            m.clear();
        }
        m.insert((b, c), found);
    });
    found
}

/// A thread a machine file names: its name and number (or whichever it
/// gives), else its maker alone.
pub fn file_thread_label(t: &crate::formats::read::FileThread) -> String {
    let number = Some(t.number.as_str()).filter(|n| !n.is_empty());
    match label(&t.name, number) {
        l if l.is_empty() => t.brand.clone(),
        l => l,
    }
}

pub fn label(name: &str, number: Option<&str>) -> String {
    match number {
        // (A thread a chart doesn't name: its number alone.)
        Some(k) if name.is_empty() => k.to_string(),
        Some(k) => format!("{name} ({k})"),
        None => name.to_string(),
    }
}

/// The design's threads, once each, in the order objects are listed: each
/// with the objects sewn in it and how many stitches they come to (the
/// Threads panel). What's off or hidden isn't sewn, so isn't a thread to
/// load.
pub fn in_design(ed: &super::Editor) -> Vec<([u8; 3], Vec<usize>, usize)> {
    let mut out: Vec<([u8; 3], Vec<usize>, usize)> = Vec::new();
    for (i, s) in ed.doc.shapes.iter().enumerate() {
        if s.params.kind == Some(crate::params::Kind::Skip) || s.params.hidden() {
            continue;
        }
        let n = ed.design.per_shape.get(i).copied().unwrap_or(0);
        match out.iter_mut().find(|(c, _, _)| *c == s.color) {
            Some(e) => {
                e.1.push(i);
                e.2 += n;
            }
            None => out.push((s.color, vec![i], n)),
        }
    }
    out
}
