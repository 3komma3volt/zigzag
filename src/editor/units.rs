//! Units (View › Units): the unit positions, sizes, distances and the grid
//! are shown and typed in. The document is always in design units (0.1 mm);
//! this is display only. Stitch lengths, spacing and pull compensation
//! are stored in millimetres and converted in the controls.
//!
//! Typed values can carry their own unit and simple arithmetic, as
//! VectorCraft's fields do (https://github.com/storytold/vectorcraft,
//! `crates/doc/src/units.rs`): `5 mm`, `1/4 in`, `10+5`, `3cm*2`. A
//! decimal comma reads as a point does (`2,5` is 2.5), as it's typed
//! where that's how numbers are written.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Unit {
    #[default]
    Mm,
    Cm,
    In,
    Pt,
    Px,
}

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::Mm, Unit::Cm, Unit::In, Unit::Pt, Unit::Px];

    /// Millimetres in one of this unit. Pixels are CSS/SVG pixels (1/96
    /// in), as SVG files are read; points are 1/72 in.
    pub fn mm(self) -> f64 {
        match self {
            Unit::Mm => 1.0,
            Unit::Cm => 10.0,
            Unit::In => 25.4,
            Unit::Pt => 25.4 / 72.0,
            Unit::Px => 25.4 / 96.0,
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::In => "in",
            Unit::Pt => "pt",
            Unit::Px => "px",
        }
    }

    /// Its name, in English: also what a typed unit is read by (see
    /// `named`), so it's translated where it's shown (`tr(u.label())`).
    pub fn label(self) -> &'static str {
        match self {
            Unit::Mm => "Millimeters",
            Unit::Cm => "Centimeters",
            Unit::In => "Inches",
            Unit::Pt => "Points",
            Unit::Px => "Pixels",
        }
    }

    /// The unit `name` names: its suffix or label (in English, or in the
    /// language in use), in any case.
    pub fn named(name: &str) -> Option<Unit> {
        let n = name.trim().to_lowercase();
        let n = n.trim_end_matches('.');
        Unit::ALL.into_iter().find(|u| {
            n == u.suffix()
                || n == u.label().to_ascii_lowercase()
                || u.label().to_ascii_lowercase().strip_suffix('s') == Some(n)
                || n == crate::i18n::tr(u.label()).to_lowercase()
                || (*u == Unit::In && (n == "inch" || n == "\""))
        })
    }

    /// Decimals a field shows (trailing zeros dropped in readouts).
    pub fn decimals(self) -> usize {
        match self {
            Unit::Mm | Unit::Pt | Unit::Px => 1,
            Unit::Cm => 2,
            Unit::In => 3,
        }
    }

    /// Design units (0.1 mm) → this unit.
    pub fn amount(self, v: f64) -> f64 {
        v / 10.0 / self.mm()
    }

    /// This unit → design units.
    pub fn to_units(self, v: f64) -> f64 {
        v * self.mm() * 10.0
    }

    /// `v` (in this unit) as a short number: `12.5`, `0.25`, `3`.
    pub fn number(self, v: f64) -> String {
        let s = format!("{:.*}", self.decimals(), v);
        let s = if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.')
        } else {
            &s
        };
        if s == "-0" { "0".into() } else { s.into() }
    }

    /// Design units `v` as a readout: `12.5 mm`, `0.492 in`.
    pub fn fmt(self, v: f64) -> String {
        format!("{} {}", self.number(self.amount(v)), self.suffix())
    }

    /// Millimetres `mm` as a readout in this unit.
    pub fn fmt_mm(self, mm: f64) -> String {
        self.fmt(mm * 10.0)
    }

    /// Steps the grid and its labels use, in this unit, smallest first:
    /// halves of an inch down to a thirty-second (an inch isn't read in
    /// tenths); 1, 2, 5 × 10ⁿ otherwise.
    fn ladder(self) -> &'static [f64] {
        match self {
            Unit::In => &[
                1.0 / 32.0,
                1.0 / 16.0,
                0.125,
                0.25,
                0.5,
                1.0,
                2.0,
                5.0,
                10.0,
            ],
            _ => &[
                0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0,
            ],
        }
    }

    /// The grid at `scale` (screen points per mm): its minor step and its
    /// labelled major step, in this unit. Minor lines are at least 8 points
    /// apart, labels at least 56; the major step is a whole number of
    /// minor ones.
    pub fn grid(self, scale: f64) -> (f64, f64) {
        let px = |s: f64| s * self.mm() * scale;
        let steps = self.ladder();
        let minor = steps
            .iter()
            .copied()
            .find(|&s| px(s) >= 8.0)
            .unwrap_or(*steps.last().unwrap());
        let whole = |s: f64| {
            let k = s / minor;
            (k - k.round()).abs() < 1e-9
        };
        let major = steps
            .iter()
            .copied()
            .find(|&s| s > minor && whole(s) && px(s) >= 56.0)
            .unwrap_or(minor * 10.0);
        (minor, major)
    }

    /// Read a typed length (`12`, `5 mm`, `1/4 in`, `10+5`, `3cm*2`, `2,5`):
    /// bare numbers are in this unit. Returns the value in this unit.
    pub fn parse(self, s: &str) -> Option<f64> {
        parse(s, self)
            .map(|mm| mm / self.mm())
            .filter(|v| v.is_finite())
    }
}

/// `s` in millimetres, bare numbers in `unit`.
fn parse(s: &str, unit: Unit) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    // `+ -` then `* /`, each split at its last operator (left to right).
    for ops in [&['+', '-'][..], &['*', '/'][..]] {
        let skip = s.chars().next().map_or(0, char::len_utf8);
        let is_sign = |i: usize| {
            matches!(s[i..].chars().next(), Some('+' | '-'))
                && s[..i]
                    .trim_end()
                    .chars()
                    .last()
                    .is_some_and(|c| "+-*/".contains(c))
        };
        let at = s
            .char_indices()
            .rev()
            .find(|&(i, c)| i >= skip && ops.contains(&c) && !is_sign(i))
            .map(|(i, _)| i);
        let Some(i) = at else { continue };
        let (l, r) = (&s[..i], &s[i + 1..]);
        if l.trim().is_empty() {
            continue;
        }
        return match &s[i..i + 1] {
            "+" => Some(parse(l, unit)? + parse(r, unit)?),
            "-" => Some(parse(l, unit)? - parse(r, unit)?),
            op => {
                // A factor is a plain number; a unit after it is the
                // whole expression's (`1/4 in` is a quarter inch).
                let (k, u) = number_unit(r)?;
                let a = parse(l, u.unwrap_or(unit))?;
                if op == "*" {
                    Some(a * k)
                } else if k == 0.0 {
                    None
                } else {
                    Some(a / k)
                }
            }
        };
    }
    let (v, u) = number_unit(s)?;
    Some(v * u.unwrap_or(unit).mm())
}

/// The language in use writes a decimal point (English, Chinese, Japanese,
/// Korean, Hindi, Bengali), not a decimal comma.
fn point_is_decimal() -> bool {
    matches!(crate::i18n::language(), "en" | "ja" | "ko" | "zh_Hans" | "hi" | "bn")
}

/// `12`, `12mm`, `1.5 in`, `2,5 cm`, `3"`: the number and its unit, if it
/// names one. A decimal comma is a decimal point (one of them: `1,000.5`
/// isn't read as anything).
fn number_unit(s: &str) -> Option<(f64, Option<Unit>)> {
    let s = s.trim();
    let end = s
        .char_indices()
        .find(|&(i, c)| {
            !(c.is_ascii_digit() || c == '.' || c == ',' || (i == 0 && (c == '-' || c == '+')))
        })
        .map_or(s.len(), |(i, _)| i);
    let (n, rest) = s.split_at(end);
    if n.contains(',') && n.contains('.') {
        return None;
    }
    // (Where a decimal point is written, "1,000" is a thousand, not one:
    // a comma before exactly three digits isn't guessed at.)
    if point_is_decimal()
        && n.split_once(',').is_some_and(|(_, f)| f.len() == 3 && f.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let v: f64 = n.replace(',', ".").parse().ok()?;
    let rest = rest.trim();
    if rest.is_empty() {
        return Some((v, None));
    }
    Some((v, Some(Unit::named(rest)?)))
}

thread_local! {
    /// The unit this thread's UI is showing (set each frame from the
    /// saved preference; each test thread has its own).
    static CURRENT: Cell<Unit> = const { Cell::new(Unit::Mm) };
}

/// The unit lengths are shown in.
pub fn current() -> Unit {
    CURRENT.with(Cell::get)
}

pub fn set_current(u: Unit) {
    CURRENT.with(|c| c.set(u));
}

/// Design units `v` as a readout in the current unit.
pub fn fmt(v: f64) -> String {
    current().fmt(v)
}

/// Millimetres as a readout in the current unit.
pub fn fmt_mm(mm: f64) -> String {
    current().fmt_mm(mm)
}

/// A width × height readout: `12.5 × 8 mm`.
pub fn fmt_size(w: f64, h: f64) -> String {
    let u = current();
    format!(
        "{} × {} {}",
        u.number(u.amount(w)),
        u.number(u.amount(h)),
        u.suffix()
    )
}
