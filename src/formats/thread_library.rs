//! Thread charts beyond the three the studio has from the makers' own data
//! (Brother, Janome, Madeira Polyneon): each maker's line, its catalog
//! numbers, names and approximate screen colors, for naming a design's
//! threads, finding one by its number and matching it in another maker's
//! line.
//!
//! The charts are text files in `thread_library/` (number, name, RRGGBB;
//! each file's first line says where it came from):
//!
//! - Marathon Rayon and Marathon Polyester: names from Marathon Australia's
//!   shop; colors from its cone photos, their lightness and saturation
//!   fitted to Marathon's own printed color cards (whose scans turn oranges
//!   red), and for a few threads whose photo is plainly another color, the
//!   card's.
//! - The rest: patchempire.com's thread color charts.
//!
//! Screen colors of thread are approximate: a match here is how alike two
//! threads look on screen, not a maker's own cross-reference.

use super::madeira_data::MADEIRA_POLYNEON;
use super::{delta_e2000, rgb_to_lab};
use std::sync::OnceLock;

/// One thread in a line.
#[derive(Clone, Copy, Debug)]
pub struct Thread {
    pub number: &'static str,
    /// As the maker (or the chart) names it; empty if it doesn't.
    pub name: &'static str,
    pub rgb: [u8; 3],
    pub lab: [f64; 3],
}

/// A maker's line of thread.
#[derive(Debug)]
pub struct Line {
    /// As settings and agents name it ("marathon-rayon").
    pub id: &'static str,
    pub maker: &'static str,
    /// The line ("Rayon"); empty for a maker with one.
    pub line: &'static str,
    /// "Marathon Rayon", or the maker alone.
    pub title: &'static str,
    /// Where the chart came from.
    pub source: &'static str,
    pub threads: Vec<Thread>,
}

impl Line {
    /// The thread by catalog number (leading zeros and case aside: "700"
    /// finds Isacord's "0700").
    pub fn find(&self, number: &str) -> Option<&Thread> {
        let want = normalize_number(number);
        self.threads
            .iter()
            .find(|t| normalize_number(t.number) == want)
    }

    /// The nearest thread to a color, and how far it is (CIEDE2000 ΔE).
    pub fn nearest(&self, c: [u8; 3]) -> (&Thread, f64) {
        let target = rgb_to_lab(c);
        self.threads
            .iter()
            .map(|t| (t, delta_e2000(target, t.lab)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("lines aren't empty")
    }
}

/// A catalog number as typed or printed, to compare: upper case, without
/// leading zeros ("0700" and "700" are one number).
pub fn normalize_number(s: &str) -> String {
    let s = s.trim().to_ascii_uppercase();
    let t = s.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.to_string() }
}

/// (id, maker, line, chart)
const CHARTS: &[(&str, &str, &str, &str)] = &[
    ("anchor", "Anchor", "", include_str!("thread_library/anchor.tsv")),
    ("coats-alcazar", "Coats", "Alcazar", include_str!("thread_library/coats-alcazar.tsv")),
    ("coats-sylko-usa", "Coats", "Sylko USA", include_str!("thread_library/coats-sylko-usa.tsv")),
    ("dmc", "DMC", "", include_str!("thread_library/dmc.tsv")),
    ("fil-tec-glide", "Fil-Tec", "Glide", include_str!("thread_library/fil-tec-glide.tsv")),
    ("floriani-polyester", "Floriani", "Polyester", include_str!("thread_library/floriani-polyester.tsv")),
    ("gunold-polyester", "Gunold", "Polyester", include_str!("thread_library/gunold-polyester.tsv")),
    ("gutermann-creativ-dekor", "Gütermann", "Creativ Dekor", include_str!("thread_library/gutermann-creativ-dekor.tsv")),
    ("hemingworth", "Hemingworth", "", include_str!("thread_library/hemingworth.tsv")),
    ("isacord-polyester", "Isacord", "Polyester", include_str!("thread_library/isacord-polyester.tsv")),
    ("madeira-burmilana", "Madeira", "Burmilana", include_str!("thread_library/madeira-burmilana.tsv")),
    ("madeira-rayon", "Madeira", "Rayon", include_str!("thread_library/madeira-rayon.tsv")),
    ("marathon-polyester", "Marathon", "Polyester", include_str!("thread_library/marathon-polyester.tsv")),
    ("marathon-rayon", "Marathon", "Rayon", include_str!("thread_library/marathon-rayon.tsv")),
    ("mettler-poly-sheen", "Mettler", "Poly Sheen", include_str!("thread_library/mettler-poly-sheen.tsv")),
    ("robison-anton-polyester", "Robison-Anton", "Polyester", include_str!("thread_library/robison-anton-polyester.tsv")),
    ("robison-anton-rayon", "Robison-Anton", "Rayon", include_str!("thread_library/robison-anton-rayon.tsv")),
    ("simthread-polyester", "Simthread", "Polyester", include_str!("thread_library/simthread-polyester.tsv")),
    ("sulky-polyester", "Sulky", "Polyester", include_str!("thread_library/sulky-polyester.tsv")),
    ("sulky-rayon", "Sulky", "Rayon", include_str!("thread_library/sulky-rayon.tsv")),
    ("wonderfil-polyester", "WonderFil", "Polyester", include_str!("thread_library/wonderfil-polyester.tsv")),
];

/// Names for Madeira Polyneon numbers (Madeira's own card names none).
const MADEIRA_POLYNEON_NAMES: &str = include_str!("thread_library/madeira-polyneon.tsv");

/// The chart's rows: (number, name, color).
fn rows(text: &'static str) -> impl Iterator<Item = (&'static str, &'static str, [u8; 3])> {
    text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).filter_map(|l| {
        let mut f = l.split('\t');
        let (number, name, hex) = (f.next()?, f.next()?, f.next()?.trim());
        let v = u32::from_str_radix(hex, 16).ok()?;
        Some((number, name, [(v >> 16) as u8, (v >> 8) as u8, v as u8]))
    })
}

/// Every line, in the maker's alphabetical order. Parsed once.
pub fn lines() -> &'static [Line] {
    static LINES: OnceLock<Vec<Line>> = OnceLock::new();
    LINES.get_or_init(|| {
        CHARTS
            .iter()
            .map(|&(id, maker, line, text)| {
                let source = text
                    .lines()
                    .next()
                    .and_then(|l| l.strip_prefix("# "))
                    .unwrap_or("");
                let mut used: Vec<[u8; 3]> = Vec::new();
                let threads = rows(text)
                    .map(|(number, name, rgb)| {
                        // A thread is found by its color (that's all a shape
                        // keeps): two threads a chart shows alike are kept a
                        // step apart (1/255, unseen), so each keeps its number;
                        // and none is a plain color a drawing hands out
                        // (#C00000, #FFFFFF), or an SVG's red would be named
                        // some maker's thread.
                        let rgb = distinct(rgb, &used);
                        used.push(rgb);
                        Thread { number, name, rgb, lab: rgb_to_lab(rgb) }
                    })
                    .collect();
                // (Made once, for the life of the program.)
                let title: &'static str = if line.is_empty() {
                    maker
                } else {
                    Box::leak(format!("{maker} {line}").into_boxed_str())
                };
                Line { id, maker, line, title, source, threads }
            })
            .collect()
    })
}

/// A color as drawing programs and hand-written SVGs give them: each
/// channel a round value (00, 33, 40, 66, 80, 99, A0, C0, CC, FF).
pub fn is_plain(c: [u8; 3]) -> bool {
    c.iter()
        .all(|v| matches!(v, 0x00 | 0x33 | 0x40 | 0x66 | 0x80 | 0x99 | 0xA0 | 0xC0 | 0xCC | 0xFF))
}

/// `c`, or the nearest color one step at a time from it that isn't in
/// `used` and isn't plain.
fn distinct(c: [u8; 3], used: &[[u8; 3]]) -> [u8; 3] {
    let free = |d: &[u8; 3]| !used.contains(d) && !is_plain(*d);
    if free(&c) {
        return c;
    }
    for step in 1..=8i16 {
        for ch in [2usize, 1, 0] {
            for sign in [1i16, -1] {
                let mut d = c;
                let v = c[ch] as i16 + sign * step;
                if !(0..=255).contains(&v) {
                    continue;
                }
                d[ch] = v as u8;
                if free(&d) {
                    return d;
                }
            }
        }
    }
    c
}

/// A line by its id: its place in [`lines`], and it.
pub fn by_id(id: &str) -> Option<(usize, &'static Line)> {
    lines().iter().enumerate().find(|(_, l)| l.id == id)
}

/// The name of a Madeira Polyneon thread by number, where the chart that
/// names it shows that number the color Madeira's own card does (within
/// ΔE 10: a name for the thread, not for another).
pub fn madeira_polyneon_name(number: &str) -> Option<&'static str> {
    static NAMES: OnceLock<std::collections::HashMap<&'static str, &'static str>> =
        OnceLock::new();
    NAMES
        .get_or_init(|| {
            rows(MADEIRA_POLYNEON_NAMES)
                .filter_map(|(n, name, rgb)| {
                    let &(r, g, b, k) = MADEIRA_POLYNEON.iter().find(|t| t.3 == n)?;
                    let close = delta_e2000(rgb_to_lab(rgb), rgb_to_lab([r, g, b])) < 10.0;
                    (close && !name.is_empty()).then_some((k, name))
                })
                .collect()
        })
        .get(number)
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chart_reads_and_keeps_one_color_per_thread() {
        assert_eq!(lines().len(), CHARTS.len());
        for l in lines() {
            assert!(l.threads.len() >= 100, "{}: {}", l.id, l.threads.len());
            assert!(!l.source.is_empty(), "{}", l.id);
            for (i, t) in l.threads.iter().enumerate() {
                assert!(
                    l.threads[..i].iter().all(|u| u.rgb != t.rgb),
                    "{} {} shares a color",
                    l.id,
                    t.number
                );
                assert!(
                    l.threads[..i].iter().all(|u| u.number != t.number),
                    "{} {} twice",
                    l.id,
                    t.number
                );
            }
        }
    }

    #[test]
    fn no_thread_is_a_plain_color() {
        for l in lines() {
            for t in &l.threads {
                assert!(!is_plain(t.rgb), "{} {} {:?}", l.id, t.number, t.rgb);
            }
        }
    }

    #[test]
    fn marathon_has_both_lines_named() {
        let (_, rayon) = by_id("marathon-rayon").unwrap();
        let (_, poly) = by_id("marathon-polyester").unwrap();
        assert!(rayon.threads.len() >= 380 && poly.threads.len() == 306);
        let named = |l: &Line| l.threads.iter().filter(|t| !t.name.is_empty()).count();
        assert!(named(rayon) >= 370 && named(poly) == 306);
        // Marathon's card shows 1044 orange-red, and the shop calls it Pumpkin.
        let t = rayon.find("1044").unwrap();
        assert!(t.rgb[0] > 180 && t.rgb[2] < 80, "{:?}", t.rgb);
    }

    #[test]
    fn numbers_are_found_as_typed() {
        let (_, isacord) = by_id("isacord-polyester").unwrap();
        assert_eq!(isacord.find("700").map(|t| t.number), isacord.find("0700").map(|t| t.number));
        let (_, rayon) = by_id("marathon-rayon").unwrap();
        assert_eq!(rayon.find("1180b").unwrap().number, "1180B");
    }

    #[test]
    fn a_threads_own_color_is_its_nearest() {
        for l in lines() {
            for t in &l.threads {
                let (n, d) = l.nearest(t.rgb);
                assert!(d < 1e-9 && n.number == t.number, "{} {}", l.id, t.number);
            }
        }
    }

    #[test]
    fn madeira_polyneon_gets_names_where_the_charts_agree() {
        let named = MADEIRA_POLYNEON
            .iter()
            .filter(|t| madeira_polyneon_name(t.3).is_some())
            .count();
        assert!(named > 250, "{named}");
    }
}
