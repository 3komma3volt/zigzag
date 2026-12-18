//! Needle placement in a tatami row and the edges where its thread turns.
//! Sides are relative to the fill angle (or direction line), independent
//! of the order and direction in which the planner sews the rows.

use crate::geom::{FillRule, P, Polyline};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FeatherSide {
    Start,
    End,
    #[default]
    Both,
}

impl FeatherSide {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "start" => Some(Self::Start),
            "end" => Some(Self::End),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Both => "both",
        }
    }
}

/// Which side of the drawn boundary receives the fine tips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FeatherPosition {
    #[default]
    Inside,
    Outside,
}

impl FeatherPosition {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "inside" => Some(Self::Inside),
            "outside" => Some(Self::Outside),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Inside => "inside",
            Self::Outside => "outside",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Texture {
    /// Number of rows before the needle pattern repeats.
    pub stagger: u32,
    /// Variation in the placement of interior stitches, percent.
    pub randomness: f64,
    /// Maximum distance a row end moves along its row, mm.
    pub feather_mm: f64,
    pub side: FeatherSide,
    pub position: FeatherPosition,
}

impl Default for Texture {
    fn default() -> Self {
        Self::STANDARD
    }
}

impl Texture {
    pub const MAX_DEPTH: f64 = 5.0;
    pub const MAX_STAGGER: u32 = 8;
    pub const STANDARD: Self = Self {
        stagger: 4,
        randomness: 0.0,
        feather_mm: 0.0,
        side: FeatherSide::Both,
        position: FeatherPosition::Inside,
    };
    pub const NATURAL: Self = Self {
        randomness: 30.0,
        ..Self::STANDARD
    };
    pub const FUR: Self = Self {
        randomness: 75.0,
        feather_mm: 1.5,
        ..Self::STANDARD
    };
    pub const THREAD_PAINTING: Self = Self {
        randomness: 50.0,
        feather_mm: 2.5,
        side: FeatherSide::End,
        ..Self::STANDARD
    };

    pub(crate) fn feathers_inside(self) -> bool {
        self.feather_mm > 0.0 && self.position == FeatherPosition::Inside
    }

    /// Keep enough of a narrow row to stitch, even at full depth on
    /// both sides. The hash belongs to the row, not the section or pass.
    pub(super) fn ends(self, k: i64, a: f64, b: f64, least: f64) -> (f64, f64) {
        if self.feather_mm <= 0.0 {
            return (a, b);
        }
        let depth = self.feather_mm * 10.0;
        let left = if self.side == FeatherSide::End {
            0.0
        } else {
            depth * noise(k, 1)
        };
        let right = if self.side == FeatherSide::Start {
            0.0
        } else {
            depth * noise(k, 2)
        };
        if self.position == FeatherPosition::Outside {
            return (a - left, b + right);
        }
        let room = ((b - a) - least.max(0.35 * (b - a))).max(0.0);
        let scale = (room / (left + right).max(1e-9)).min(1.0);
        (a + left * scale, b - right * scale)
    }

    /// Jitter each interior point inside its own interval. Leave a little
    /// slack in the pitch first so even two adjacent points displaced away
    /// from one another still fit the length limit. A separate row phase
    /// breaks the regular stagger without disturbing point order.
    pub(in crate::stitch) fn needles(self, k: i64, lo: f64, hi: f64, len: f64, min: f64) -> Vec<f64> {
        let repeat = self.stagger.max(1) as i64;
        let phase = k.rem_euclid(repeat) as f64;
        if self.randomness <= 0.0 {
            // Keep the original arithmetic (including its rounding).
            let off = phase * len / repeat as f64;
            let first = ((lo - off) / len).ceil() as i64;
            let last = ((hi - off) / len).floor() as i64;
            return (first..=last).map(|i| off + i as f64 * len).collect();
        }
        let amount = (self.randomness / 100.0).min(1.0);
        let slack = (len * 0.24 * amount).min((len - min).max(0.0) * 0.49);
        let pitch = len - slack;
        let off = (phase / repeat as f64 + amount * (noise(k, 3) - 0.5)) * pitch;
        let first = ((lo - off - slack * 0.5) / pitch).ceil() as i64;
        let last = ((hi - off + slack * 0.5) / pitch).floor() as i64;
        (first..=last)
            .map(|i| off + i as f64 * pitch + slack * (noise(k, (i as u64) ^ (1 << 62)) - 0.5))
            .filter(|&x| x >= lo && x <= hi)
            .collect()
    }

    /// The fewest needle points between `a` and `b`, a row's pattern points
    /// (or its ends), that keep every stitch within `len`, into `out`: none
    /// where one stitch does. They're put off center by the row's stagger,
    /// as far as the length leaves room for, so that row over row they
    /// don't draw a line of their own.
    pub(super) fn between(self, k: i64, a: f64, b: f64, len: f64, min: f64, out: &mut Vec<f64>) {
        let gap = b - a;
        if len <= 0.0 || gap <= len + 1e-9 {
            return;
        }
        let mut n = (gap / len - 1e-9).ceil();
        // (All but full stitches can't be put anywhere else: one more.)
        if len - gap / n < 0.15 * len {
            n += 1.0;
        }
        let step = gap / n;
        // How far they can go before a stitch is too long, or too short.
        let room = (len - step).min(step - min.max(0.2 * len)).max(0.0);
        let repeat = self.stagger.max(1) as i64;
        let even = (2.0 * k.rem_euclid(repeat) as f64 + 1.0) / repeat as f64 - 1.0;
        let amount = (self.randomness / 100.0).clamp(0.0, 1.0);
        let off = room * (even + amount * (2.0 * noise(k, a.to_bits()) - 1.0 - even));
        out.extend((1..n as i64).map(|i| a + i as f64 * step + off));
    }

    /// Where another color can be cut away, or underlay and travel sewn.
    /// Outside tips leave the whole original shape solid. Inside, subtract
    /// the band swept by every boundary (holes too) along the selected
    /// direction. On bends the direction varies, so reserve a margin
    /// around the whole shape instead.
    pub(crate) fn core(
        self,
        rings: &[Polyline],
        rule: FillRule,
        angle: f64,
        guided: bool,
    ) -> (Vec<Polyline>, FillRule) {
        if !self.feathers_inside() {
            return (rings.to_vec(), rule);
        }
        let depth = self.feather_mm * 10.0;
        if guided {
            return (crate::boolean::offset(rings, rule, -depth), FillRule::EvenOdd);
        }
        let step = P::new(angle.cos(), angle.sin()) * depth;
        let lo = if self.side == FeatherSide::Start {
            P::default()
        } else {
            step * -1.0
        };
        let hi = if self.side == FeatherSide::End {
            P::default()
        } else {
            step
        };
        let mut band = Vec::new();
        for ring in crate::boolean::normalize(rings, rule) {
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let mut strip = vec![a + lo, b + lo, b + hi, a + hi];
                let area = crate::geom::cross(b - a, hi - lo);
                if area.abs() < 1e-9 {
                    continue;
                }
                if area < 0.0 {
                    strip.reverse();
                }
                band.push(strip);
            }
        }
        (crate::boolean::difference(rings, rule, &band), FillRule::EvenOdd)
    }
}

// SplitMix64's finalizer. Coordinate-based so a change to a different
// section, a move with the origin, or a replan can't reshuffle the thread.
pub(in crate::stitch) fn noise(row: i64, slot: u64) -> f64 {
    let mut x = (row as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ slot;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}
