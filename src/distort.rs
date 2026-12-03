//! Distort & Transform effects: Free Distort, Pucker & Bloat, Roughen,
//! Transform, Tweak, Twist and Zig Zag, as in Illustrator's Effect menu.
//!
//! Ported from VectorCraft (the ArtCraft team, MIT OR Apache-2.0):
//! the effects from `crates/effects/src/distort.rs` and `util.rs`, and the
//! mapping of a path through a function that isn't a straight-line one from
//! `crates/doc/src/live/warp.rs`, onto ZigZag's own path types.
//!
//! What differs from VectorCraft's:
//!
//! - An effect is a value of [`Effect`] with its own text form (kept with
//!   the element it distorts, see `document::effects`), not a JSON object.
//! - Lengths are in the units of the path (design units in the studio:
//!   0.1 mm), and Roughen's detail is points per centimetre, where
//!   VectorCraft has typographic points and points per inch.
//! - Roughen spaces its points evenly along the path's length whatever its
//!   size (VectorCraft does when the size is 0, and by the curve's
//!   parameter otherwise, which bunches them near a straight line's ends):
//!   even points are what a row of stitches wants.
//! - Transform's copies are more subpaths of the one path, so they sew as
//!   one object; its options for patterns and stroke weights aren't here.
//!   A positive angle turns clockwise, as ZigZag's Rotate does
//!   (VectorCraft's Transform effect turns counter-clockwise).

use crate::bezier::{Anchor, BezPath, SubPath, cubic_at, split_cubic};
use crate::geom::{Affine, Bounds, P, affine_mul};

/// Most anchors an effect makes of a path (or its own count, when that's
/// more): far past what a design sews, and soon enough to stay quick.
pub const MAX_ANCHORS: usize = 20_000;

/// Design units in a centimetre: Roughen's detail is points per this far.
const CM: f64 = 100.0;

/// Which effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    FreeDistort,
    PuckerBloat,
    Roughen,
    Transform,
    Tweak,
    Twist,
    ZigZag,
}

impl Kind {
    /// In the order of the menu.
    pub const ALL: [Kind; 7] = [
        Kind::FreeDistort,
        Kind::PuckerBloat,
        Kind::Roughen,
        Kind::Transform,
        Kind::Tweak,
        Kind::Twist,
        Kind::ZigZag,
    ];

    /// The name it's kept under in a document.
    pub fn name(self) -> &'static str {
        match self {
            Kind::FreeDistort => "free-distort",
            Kind::PuckerBloat => "pucker-bloat",
            Kind::Roughen => "roughen",
            Kind::Transform => "transform",
            Kind::Tweak => "tweak",
            Kind::Twist => "twist",
            Kind::ZigZag => "zig-zag",
        }
    }

    pub fn named(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The effect as its window opens: Illustrator's and VectorCraft's
    /// settings, with lengths that suit thread (a 1 mm ridge, a jitter of
    /// a few percent) rather than print.
    pub fn default_effect(self) -> Effect {
        match self {
            Kind::FreeDistort => Effect::FreeDistort { corners: UNIT_BOX },
            Kind::PuckerBloat => Effect::PuckerBloat { amount: 0.0 },
            Kind::Roughen => Effect::Roughen {
                size: 3.0,
                relative: true,
                detail: 4.0,
                smooth: true,
                seed: 0,
            },
            Kind::Transform => Effect::Transform(Transform::default()),
            Kind::Tweak => Effect::Tweak {
                h: 5.0,
                v: 5.0,
                relative: true,
                anchors: true,
                ins: true,
                outs: true,
                seed: 0,
            },
            Kind::Twist => Effect::Twist { angle: 0.0 },
            Kind::ZigZag => Effect::ZigZag {
                size: 10.0,
                relative: false,
                ridges: 4,
                smooth: true,
            },
        }
    }
}

/// The corners of the box Free Distort starts from: top left, top right,
/// bottom right, bottom left, as shares of the bounds.
pub const UNIT_BOX: [P; 4] = [
    P::new(0.0, 0.0),
    P::new(1.0, 0.0),
    P::new(1.0, 1.0),
    P::new(0.0, 1.0),
];

/// The Transform effect: scale, turn and reflect about a point of the
/// bounds, then move; `copies` more times, each from the last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Percent.
    pub scale_h: f64,
    pub scale_v: f64,
    /// Right and down.
    pub move_h: f64,
    pub move_v: f64,
    /// Degrees, clockwise (as Object › Rotate and the Transform panel).
    pub rotate: f64,
    pub copies: usize,
    /// Flip left to right, and top to bottom.
    pub reflect_x: bool,
    pub reflect_y: bool,
    /// The point of the bounds' 3 × 3 grid it scales, turns and reflects
    /// about: 0 top left, 4 the centre, 8 bottom right.
    pub reference: u8,
    /// Each scale goes a random share of the way from 100 % to its value,
    /// each move and the angle a random share of theirs.
    pub random: bool,
    pub seed: u64,
}

impl Default for Transform {
    fn default() -> Self {
        Transform {
            scale_h: 100.0,
            scale_v: 100.0,
            move_h: 0.0,
            move_v: 0.0,
            rotate: 0.0,
            copies: 0,
            reflect_x: false,
            reflect_y: false,
            reference: 4,
            random: false,
            seed: 0,
        }
    }
}

/// Largest scale (%) and move the Transform effect takes.
const MAX_SCALE: f64 = 100_000.0;
const MAX_MOVE: f64 = 1.0e7;
/// Its copies stop before one reaches further than this from the origin.
const MAX_REACH: f64 = 1.0e9;
pub const MAX_COPIES: usize = 1000;
pub const MAX_RIDGES: usize = 100;
/// Roughen's finest detail, points per centimetre.
pub const MAX_DETAIL: f64 = 40.0;

impl Transform {
    /// The one transformation, for bounds `b`. Each copy applies it once
    /// more to the last.
    pub fn affine(&self, b: Bounds) -> Affine {
        let share = |k: u64| {
            if self.random {
                (noise(self.seed, k, 0, 0) + 1.0) / 2.0
            } else {
                1.0
            }
        };
        let scale = |v: f64, k: u64| {
            1.0 + (finite(v, 100.0).clamp(-MAX_SCALE, MAX_SCALE) / 100.0 - 1.0) * share(k)
        };
        let moved = |v: f64, k: u64| finite(v, 0.0).clamp(-MAX_MOVE, MAX_MOVE) * share(k);
        let flip = |on: bool| if on { -1.0 } else { 1.0 };
        let o = reference_point(b, self.reference);
        let (sx, sy) = (
            scale(self.scale_h, 0) * flip(self.reflect_x),
            scale(self.scale_v, 1) * flip(self.reflect_y),
        );
        let (dx, dy) = (moved(self.move_h, 2), moved(self.move_v, 3));
        // (y runs down, so a positive turn is clockwise on the page.)
        let (sin, cos) = (finite(self.rotate, 0.0) * share(4)).to_radians().sin_cos();
        let about = affine_mul(
            [cos, sin, -sin, cos, 0.0, 0.0],
            affine_mul(
                [sx, 0.0, 0.0, sy, 0.0, 0.0],
                [1.0, 0.0, 0.0, 1.0, -o.x, -o.y],
            ),
        );
        affine_mul([1.0, 0.0, 0.0, 1.0, o.x + dx, o.y + dy], about)
    }

    fn apply(&self, path: &BezPath, b: Bounds, max: usize) -> BezPath {
        let m = self.affine(b);
        let copies = self.copies.min(MAX_COPIES);
        if copies == 0 {
            return crate::bezier::transform(path, m);
        }
        let each = anchor_count(path);
        let mut anchors = each;
        let mut out = path.clone();
        let mut cur = path.clone();
        for _ in 0..copies {
            anchors = anchors.saturating_add(each);
            if anchors > max {
                break;
            }
            cur = crate::bezier::transform(&cur, m);
            let within = cur
                .iter()
                .flat_map(|sp| &sp.anchors)
                .all(|a| a.p.x.abs() <= MAX_REACH && a.p.y.abs() <= MAX_REACH);
            if !within {
                break;
            }
            out.extend(cur.iter().cloned());
        }
        out
    }
}

/// A point of bounds `b`'s 3 × 3 grid: 0 top left, 4 the centre, 8 bottom right.
pub fn reference_point(b: Bounds, index: u8) -> P {
    let c = b.center();
    let xs = [b.min.x, c.x, b.max.x];
    let ys = [b.min.y, c.y, b.max.y];
    P::new(xs[index as usize % 3], ys[(index as usize / 3).min(2)])
}

/// One effect and its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// The bounds' corners move to `corners` (shares of the bounds), and
    /// everything inside goes with them.
    FreeDistort {
        corners: [P; 4],
    },
    /// Percent, -200 (pucker: the anchors pulled out into points) to 200
    /// (bloat: the sides bulged out between anchors pulled in).
    PuckerBloat {
        amount: f64,
    },
    /// Points every so often along the path, each moved at random by up to
    /// `size`: percent of the bounds' mean side when `relative`, a length
    /// otherwise. `detail` is points per centimetre.
    Roughen {
        size: f64,
        relative: bool,
        detail: f64,
        smooth: bool,
        seed: u64,
    },
    Transform(Transform),
    /// Anchors and handles moved at random by up to `h` across and `v` down:
    /// percent of the bounds' width and height when `relative`.
    Tweak {
        h: f64,
        v: f64,
        relative: bool,
        anchors: bool,
        ins: bool,
        outs: bool,
        seed: u64,
    },
    /// Degrees, clockwise: all of it at the centre, none at the bounds' corners.
    Twist {
        angle: f64,
    },
    /// `ridges` points along each segment, pushed `size` to one side and
    /// the other in turn: percent of the bounds' mean side when `relative`.
    ZigZag {
        size: f64,
        relative: bool,
        ridges: usize,
        smooth: bool,
    },
}

fn finite(v: f64, or: f64) -> f64 {
    if v.is_finite() { v } else { or }
}

impl Effect {
    pub fn kind(&self) -> Kind {
        match self {
            Effect::FreeDistort { .. } => Kind::FreeDistort,
            Effect::PuckerBloat { .. } => Kind::PuckerBloat,
            Effect::Roughen { .. } => Kind::Roughen,
            Effect::Transform(_) => Kind::Transform,
            Effect::Tweak { .. } => Kind::Tweak,
            Effect::Twist { .. } => Kind::Twist,
            Effect::ZigZag { .. } => Kind::ZigZag,
        }
    }

    /// The effect for a path `k` times the size: its lengths `k` times as
    /// long (percentages and angles are as they were).
    pub fn scaled(&self, k: f64) -> Effect {
        if !(k.is_finite() && k > 0.0) {
            return *self;
        }
        let mut e = *self;
        match &mut e {
            Effect::Roughen {
                size,
                relative,
                detail,
                ..
            } => {
                if !*relative {
                    *size *= k;
                }
                *detail /= k;
            }
            Effect::Transform(t) => {
                t.move_h *= k;
                t.move_v *= k;
            }
            Effect::Tweak { h, v, relative, .. } if !*relative => {
                *h *= k;
                *v *= k;
            }
            Effect::ZigZag { size, relative, .. } if !*relative => *size *= k,
            _ => {}
        }
        e
    }

    /// The effect for the `n`th of several objects: what it draws at random
    /// differs from one to the next (and is the same on every redraw).
    pub fn for_object(&self, n: usize) -> Effect {
        let mut e = *self;
        match &mut e {
            Effect::Roughen { seed, .. } | Effect::Tweak { seed, .. } => {
                *seed = seed.wrapping_add(n as u64)
            }
            Effect::Transform(t) => t.seed = t.seed.wrapping_add(n as u64),
            _ => {}
        }
        e
    }

    /// The number its random moves are drawn from, for those that have any.
    pub fn seed_mut(&mut self) -> Option<&mut u64> {
        match self {
            Effect::Roughen { seed, .. } | Effect::Tweak { seed, .. } => Some(seed),
            Effect::Transform(t) if t.random => Some(&mut t.seed),
            _ => None,
        }
    }

    /// Whether it leaves every path as it is.
    pub fn is_identity(&self) -> bool {
        match *self {
            Effect::FreeDistort { corners } => corners == UNIT_BOX,
            Effect::PuckerBloat { amount } => amount == 0.0,
            Effect::Roughen { .. } => false,
            Effect::Transform(t) => {
                t.copies == 0
                    && t.scale_h == 100.0
                    && t.scale_v == 100.0
                    && t.move_h == 0.0
                    && t.move_v == 0.0
                    && t.rotate == 0.0
                    && !t.reflect_x
                    && !t.reflect_y
            }
            Effect::Tweak {
                h,
                v,
                anchors,
                ins,
                outs,
                ..
            } => (h == 0.0 && v == 0.0) || !(anchors || ins || outs),
            Effect::Twist { angle } => angle == 0.0,
            Effect::ZigZag { size, ridges, .. } => size == 0.0 && ridges == 0,
        }
    }

    /// `path` with the effect on it, for bounds `b` (the path's own, or
    /// those of everything distorted together with it), making at most
    /// `max` anchors (or the path's own count, when that's more).
    pub fn apply(&self, path: &BezPath, b: Bounds, max: usize) -> BezPath {
        if b.is_empty() || path.is_empty() {
            return path.clone();
        }
        match *self {
            Effect::FreeDistort { corners } => free_distort(path, b, corners, max),
            Effect::PuckerBloat { amount } => pucker_bloat(path, b, amount),
            Effect::Roughen {
                size,
                relative,
                detail,
                smooth,
                seed,
            } => roughen(path, b, size, relative, detail, smooth, seed, max),
            Effect::Transform(t) => t.apply(path, b, max),
            Effect::Tweak {
                h,
                v,
                relative,
                anchors,
                ins,
                outs,
                seed,
            } => tweak(path, b, h, v, relative, [anchors, ins, outs], seed),
            Effect::Twist { angle } => twist(path, b, angle, max),
            Effect::ZigZag {
                size,
                relative,
                ridges,
                smooth,
            } => zig_zag(path, b, size, relative, ridges, smooth, max),
        }
    }

    /// The effect as text: its name, then `key=value` settings.
    pub fn text(&self) -> String {
        let on = |b: bool| if b { "1" } else { "0" };
        let points = |smooth: bool| if smooth { "smooth" } else { "corner" };
        let name = self.kind().name();
        match *self {
            Effect::FreeDistort { corners } => {
                let c: Vec<String> = corners
                    .iter()
                    .flat_map(|p| [p.x, p.y])
                    .map(|v| v.to_string())
                    .collect();
                format!("{name} corners={}", c.join(","))
            }
            Effect::PuckerBloat { amount } => format!("{name} amount={amount}"),
            Effect::Roughen {
                size,
                relative,
                detail,
                smooth,
                seed,
            } => format!(
                "{name} size={size} relative={} detail={detail} points={} seed={seed}",
                on(relative),
                points(smooth)
            ),
            Effect::Transform(t) => format!(
                "{name} scale-h={} scale-v={} move-h={} move-v={} rotate={} copies={} reflect-x={} reflect-y={} reference={} random={} seed={}",
                t.scale_h,
                t.scale_v,
                t.move_h,
                t.move_v,
                t.rotate,
                t.copies,
                on(t.reflect_x),
                on(t.reflect_y),
                t.reference,
                on(t.random),
                t.seed
            ),
            Effect::Tweak {
                h,
                v,
                relative,
                anchors,
                ins,
                outs,
                seed,
            } => format!(
                "{name} h={h} v={v} relative={} anchors={} in={} out={} seed={seed}",
                on(relative),
                on(anchors),
                on(ins),
                on(outs)
            ),
            Effect::Twist { angle } => format!("{name} angle={angle}"),
            Effect::ZigZag {
                size,
                relative,
                ridges,
                smooth,
            } => format!(
                "{name} size={size} relative={} ridges={ridges} points={}",
                on(relative),
                points(smooth)
            ),
        }
    }

    /// What [`Effect::text`] wrote. A setting that's missing, or isn't a
    /// number, is the one the effect's window opens with; a name that isn't
    /// an effect's is `None`.
    pub fn read(text: &str) -> Option<Effect> {
        let mut words = text.split_ascii_whitespace();
        let kind = Kind::named(words.next()?)?;
        let rest: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
        let get = |key: &str| rest.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let num = |key: &str, or: f64, range: std::ops::RangeInclusive<f64>| {
            get(key)
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .map_or(or, |v| v.clamp(*range.start(), *range.end()))
        };
        let flag = |key: &str, or: bool| get(key).map_or(or, |v| v == "1" || v == "true");
        let whole = |key: &str, or: u64, most: u64| {
            get(key)
                .and_then(|v| v.parse::<u64>().ok())
                .map_or(or, |v| v.min(most))
        };
        let smooth = |or: bool| get("points").map_or(or, |v| !v.eq_ignore_ascii_case("corner"));
        Some(match kind.default_effect() {
            Effect::FreeDistort { mut corners } => {
                let vals: Vec<f64> = get("corners")
                    .unwrap_or("")
                    .split(',')
                    .map(|v| {
                        v.parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .unwrap_or(f64::NAN)
                    })
                    .collect();
                for (i, c) in corners.iter_mut().enumerate() {
                    if let (Some(&x), Some(&y)) = (vals.get(2 * i), vals.get(2 * i + 1))
                        && !x.is_nan()
                        && !y.is_nan()
                    {
                        *c = P::new(x.clamp(-1e3, 1e3), y.clamp(-1e3, 1e3));
                    }
                }
                Effect::FreeDistort { corners }
            }
            Effect::PuckerBloat { amount } => Effect::PuckerBloat {
                amount: num("amount", amount, -200.0..=200.0),
            },
            Effect::Roughen {
                size,
                relative,
                detail,
                smooth: s,
                seed,
            } => Effect::Roughen {
                size: num("size", size, 0.0..=1e4),
                relative: flag("relative", relative),
                detail: num("detail", detail, 0.0..=1e6),
                smooth: smooth(s),
                seed: whole("seed", seed, u64::MAX),
            },
            Effect::Transform(t) => Effect::Transform(Transform {
                scale_h: num("scale-h", t.scale_h, -MAX_SCALE..=MAX_SCALE),
                scale_v: num("scale-v", t.scale_v, -MAX_SCALE..=MAX_SCALE),
                move_h: num("move-h", t.move_h, -MAX_MOVE..=MAX_MOVE),
                move_v: num("move-v", t.move_v, -MAX_MOVE..=MAX_MOVE),
                rotate: num("rotate", t.rotate, -3600.0..=3600.0),
                copies: whole("copies", 0, MAX_COPIES as u64) as usize,
                reflect_x: flag("reflect-x", t.reflect_x),
                reflect_y: flag("reflect-y", t.reflect_y),
                reference: whole("reference", 4, 8) as u8,
                random: flag("random", t.random),
                seed: whole("seed", t.seed, u64::MAX),
            }),
            Effect::Tweak {
                h,
                v,
                relative,
                anchors,
                ins,
                outs,
                seed,
            } => Effect::Tweak {
                h: num("h", h, 0.0..=1e4),
                v: num("v", v, 0.0..=1e4),
                relative: flag("relative", relative),
                anchors: flag("anchors", anchors),
                ins: flag("in", ins),
                outs: flag("out", outs),
                seed: whole("seed", seed, u64::MAX),
            },
            Effect::Twist { angle } => Effect::Twist {
                angle: num("angle", angle, -3600.0..=3600.0),
            },
            Effect::ZigZag {
                size,
                relative,
                ridges,
                smooth: s,
            } => Effect::ZigZag {
                size: num("size", size, -1e4..=1e4),
                relative: flag("relative", relative),
                ridges: whole("ridges", ridges as u64, MAX_RIDGES as u64) as usize,
                smooth: smooth(s),
            },
        })
    }
}

pub fn anchor_count(path: &BezPath) -> usize {
    path.iter().map(|sp| sp.anchors.len()).sum()
}

/// Deterministic hash noise in [-1, 1] for (seed, a, b, c): the same jitter
/// on every redraw (VectorCraft's, a splitmix64 finaliser).
fn noise(seed: u64, a: u64, b: u64, c: u64) -> f64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ a.wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ b.wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ c;
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// Mean side of a box: what "relative" sizes are percentages of.
fn mean_size(b: Bounds) -> f64 {
    (b.width().abs() + b.height().abs()) / 2.0
}

fn diag(b: Bounds) -> f64 {
    b.width().hypot(b.height()).max(1e-6)
}

fn is_line(c: &[P; 4]) -> bool {
    c[1] == c[0] && c[2] == c[3]
}

/// Segment `a → b` as a cubic; a straight line gets handles a third of the
/// way from each end, so that a map that bends things bends it.
fn seg_cubic(sp: &SubPath, a: usize, b: usize) -> [P; 4] {
    let c = sp.cubic(a, b);
    if is_line(&c) {
        [
            c[0],
            c[0].lerp(c[3], 1.0 / 3.0),
            c[0].lerp(c[3], 2.0 / 3.0),
            c[3],
        ]
    } else {
        c
    }
}

fn poly_len(c: &[P; 4]) -> f64 {
    c[0].dist(c[1]) + c[1].dist(c[2]) + c[2].dist(c[3])
}

/// The part of a cubic between `t0` and `t1`.
fn subsegment(c: &[P; 4], t0: f64, t1: f64) -> [P; 4] {
    let left = if t1 >= 1.0 { *c } else { split_cubic(c, t1).0 };
    if t0 <= 0.0 {
        return left;
    }
    split_cubic(&left, (t0 / t1).clamp(0.0, 1.0)).1
}

/// How far along a cubic each of [`CubicLen::STEPS`] even steps of `t` is.
struct CubicLen {
    at: [f64; CubicLen::STEPS + 1],
}

impl CubicLen {
    const STEPS: usize = 64;

    fn new(c: &[P; 4]) -> CubicLen {
        let mut at = [0.0; Self::STEPS + 1];
        let (mut len, mut was) = (0.0, c[0]);
        for (k, at) in at.iter_mut().enumerate().skip(1) {
            let p = cubic_at(c, k as f64 / Self::STEPS as f64);
            len += was.dist(p);
            (*at, was) = (len, p);
        }
        CubicLen { at }
    }

    fn total(&self) -> f64 {
        self.at[Self::STEPS]
    }

    /// The `t` that's `s` along.
    fn t(&self, s: f64) -> f64 {
        let total = self.total();
        if !(total.is_finite() && total > 1e-9) {
            return 0.0;
        }
        let s = s.clamp(0.0, total);
        let j = self.at.partition_point(|&x| x <= s).clamp(1, Self::STEPS);
        let (from, to) = (self.at[j - 1], self.at[j]);
        let part = if to > from {
            (s - from) / (to - from)
        } else {
            0.0
        };
        ((j - 1) as f64 + part.clamp(0.0, 1.0)) / Self::STEPS as f64
    }
}

/// A segment and how far along it things are. A straight line is the cubic
/// with handles a third of the way from each end, which goes along it at an
/// even pace.
struct Measured {
    c: [P; 4],
    len: CubicLen,
    line: bool,
}

/// A subpath's segments, measured: segment `i` starts at anchor `i`.
fn measured(sp: &SubPath) -> Vec<Measured> {
    sp.segments()
        .into_iter()
        .map(|(a, z)| {
            let c = seg_cubic(sp, a, z);
            Measured {
                len: CubicLen::new(&c),
                line: is_line(&sp.cubic(a, z)),
                c,
            }
        })
        .collect()
}

/// Most pieces [`map_pieces`] splits one segment into.
const MAX_PIECES: usize = 64;

/// How many pieces of about `piece` a segment `len` long is split into:
/// one to `most`.
fn pieces(len: f64, piece: f64, most: usize) -> usize {
    ((len / piece).ceil() as usize).clamp(1, most.max(1))
}

/// The piece length to split segments of lengths `lens` with ([`pieces`],
/// at most `most` each) so that the pieces past each segment's first number
/// at most `room`: `piece` when they already do, longer pieces otherwise.
fn fit_piece(lens: &[f64], piece: f64, most: usize, room: usize) -> f64 {
    let added = lens
        .iter()
        .map(|&len| pieces(len, piece, most) - 1)
        .fold(0, usize::saturating_add);
    if added <= room {
        return piece;
    }
    if room == 0 {
        return f64::INFINITY;
    }
    piece.max(lens.iter().filter(|len| !len.is_nan()).sum::<f64>() / room as f64)
}

/// Every point of `path` through `f`, a map that needn't keep lines
/// straight. Segments are split into pieces no longer than about
/// `max_piece` (up to 64 a segment, fewer where that would make more than
/// `max` anchors) and their ends and handles mapped: `handle(point, handle)`
/// says where each handle goes.
fn map_pieces(
    path: &BezPath,
    max_piece: f64,
    max: usize,
    f: &impl Fn(P) -> P,
    handle: impl Fn(P, P) -> P,
) -> BezPath {
    let mut max_piece = max_piece.max(1e-3);
    // Each segment adds one anchor per piece past its first.
    let room = max.saturating_sub(anchor_count(path));
    let segs: usize = path.iter().map(|sp| sp.segments().len()).sum();
    if segs.saturating_mul(MAX_PIECES - 1) > room {
        let lens: Vec<f64> = path
            .iter()
            .flat_map(|sp| {
                sp.segments()
                    .into_iter()
                    .map(|(a, b)| poly_len(&seg_cubic(sp, a, b)))
            })
            .collect();
        max_piece = fit_piece(&lens, max_piece, MAX_PIECES, room);
    }
    let mut out = Vec::with_capacity(path.len());
    for sp in path {
        if sp.anchors.is_empty() {
            continue;
        }
        let segs = sp.segments();
        let mut res: Vec<Anchor> = Vec::new();
        let mut pending_in: Option<P> = None;
        for (i, a) in sp.anchors.iter().enumerate() {
            let h_in = pending_in.take().unwrap_or_else(|| handle(a.p, a.h_in));
            res.push(Anchor {
                p: f(a.p),
                h_in,
                h_out: handle(a.p, a.h_out),
            });
            // (Segment `i` starts at anchor `i`.)
            let Some(&(from, to)) = segs.get(i) else {
                continue;
            };
            let c = seg_cubic(sp, from, to);
            let k = pieces(poly_len(&c), max_piece, MAX_PIECES);
            for j in 0..k {
                let sub = if k == 1 {
                    c
                } else {
                    subsegment(&c, j as f64 / k as f64, (j + 1) as f64 / k as f64)
                };
                if let Some(last) = res.last_mut() {
                    last.h_out = handle(sub[0], sub[1]);
                }
                if j + 1 < k {
                    let p = f(sub[3]);
                    res.push(Anchor {
                        p,
                        h_in: handle(sub[3], sub[2]),
                        h_out: p,
                    });
                } else {
                    pending_in = Some(handle(sub[3], sub[2]));
                }
            }
        }
        if let Some(h) = pending_in
            && sp.closed
            && let Some(first) = res.first_mut()
        {
            first.h_in = h;
        }
        out.push(SubPath {
            anchors: res,
            closed: sp.closed,
        });
    }
    out
}

/// [`map_pieces`] with each handle mapped as a point of its own.
fn map_nonlinear(path: &BezPath, max_piece: f64, max: usize, f: impl Fn(P) -> P) -> BezPath {
    map_pieces(path, max_piece, max, &f, |_, h| f(h))
}

/// Where corners (shares of the bounds) put the bounds' corners.
pub fn free_distort_corners(b: Bounds, corners: [P; 4]) -> [P; 4] {
    let (w, h) = (b.width().max(1e-9), b.height().max(1e-9));
    corners.map(|q| P::new(b.min.x + q.x * w, b.min.y + q.y * h))
}

/// Free Distort: the bounding box mapped onto four new corners, straight
/// lines across it staying straight in each direction (a bilinear map).
fn free_distort(path: &BezPath, b: Bounds, corners: [P; 4], max: usize) -> BezPath {
    let c = free_distort_corners(b, corners);
    let (w, h) = (b.width().max(1e-9), b.height().max(1e-9));
    let f = |q: P| {
        let u = (q.x - b.min.x) / w;
        let v = (q.y - b.min.y) / h;
        let top = c[0].lerp(c[1], u);
        let bottom = c[3].lerp(c[2], u);
        top.lerp(bottom, v)
    };
    map_nonlinear(path, diag(b) / 16.0, max, f)
}

/// Pucker & Bloat: anchors move toward (bloat) or away from (pucker) the
/// centre, handles the opposite way.
fn pucker_bloat(path: &BezPath, b: Bounds, amount: f64) -> BezPath {
    let a = finite(amount, 0.0).clamp(-200.0, 200.0) / 100.0;
    if a == 0.0 {
        return path.clone();
    }
    let c = b.center();
    let mut res = path.clone();
    for (sp, orig) in res.iter_mut().zip(path) {
        // Lines have no handles: give them handles a third of the way
        // along before distorting, so that they bulge.
        for (i, j) in orig.segments() {
            let cub = seg_cubic(orig, i, j);
            sp.anchors[i].h_out = cub[1];
            sp.anchors[j].h_in = cub[2];
        }
        for an in &mut sp.anchors {
            *an = Anchor {
                p: an.p.lerp(c, a * 0.5),
                h_in: an.h_in.lerp(c, -a * 0.5),
                h_out: an.h_out.lerp(c, -a * 0.5),
            };
        }
    }
    res
}

/// Most points Roughen makes of one segment.
const MAX_ROUGHEN_POINTS: usize = 2000;

/// A smooth subpath through `pts` (Catmull-Rom tangents).
fn catmull_rom(pts: &[P], closed: bool) -> SubPath {
    let n = pts.len();
    if n < 3 {
        return polyline(pts, closed);
    }
    let anchors = (0..n)
        .map(|i| {
            let prev = if i == 0 {
                if closed { pts[n - 1] } else { pts[0] }
            } else {
                pts[i - 1]
            };
            let next = if i == n - 1 {
                if closed { pts[0] } else { pts[n - 1] }
            } else {
                pts[i + 1]
            };
            let t = turn_tangent(prev, pts[i], next) * (1.0 / 6.0);
            Anchor {
                p: pts[i],
                h_in: pts[i] - t,
                h_out: pts[i] + t,
            }
        })
        .collect();
    SubPath { anchors, closed }
}

/// The Catmull-Rom tangent `next − prev` at `p`. Where the path turns back
/// sharply that shrinks to nothing and the anchor would be a cusp, so it's
/// kept at least half as long as the longer chord, along the bisector of
/// the two: the turn becomes a round hairpin.
fn turn_tangent(prev: P, p: P, next: P) -> P {
    let t = next - prev;
    let (a, b) = (p - prev, next - p);
    let floor = 0.5 * a.len().max(b.len());
    if t.len() >= floor {
        return t;
    }
    let zero = P::new(0.0, 0.0);
    let (u, v) = (a.norm(), b.norm());
    let mut d = (u + v).norm();
    if d == zero {
        d = P::new(-u.y, u.x);
    }
    if d == zero { t } else { d * floor }
}

fn polyline(pts: &[P], closed: bool) -> SubPath {
    SubPath {
        anchors: pts.iter().map(|&p| Anchor::corner(p)).collect(),
        closed,
    }
}

/// Roughen: points every so often along the path (`detail` to the
/// centimetre), each moved at random by up to the size. Where that would
/// make more than `max` anchors the points are spaced further apart. At
/// size 0 no point moves: each segment is split into its pieces and the
/// outline stays as it is.
#[allow(clippy::too_many_arguments)]
fn roughen(
    path: &BezPath,
    b: Bounds,
    size: f64,
    relative: bool,
    detail: f64,
    smooth: bool,
    seed: u64,
    max: usize,
) -> BezPath {
    let size = finite(size, 0.0).clamp(0.0, 1e4);
    let amp = if relative {
        size / 100.0 * mean_size(b)
    } else {
        size
    };
    let detail = finite(detail, 0.0).max(0.0);
    let spacing = if detail > 0.0 {
        CM / detail
    } else {
        f64::INFINITY
    };
    let tables: Vec<Vec<Measured>> = path.iter().map(measured).collect();
    let lens: Vec<f64> = tables.iter().flatten().map(|m| m.len.total()).collect();
    // A segment of k pieces adds k - 1 anchors to the path.
    let spacing = fit_piece(
        &lens,
        spacing,
        MAX_ROUGHEN_POINTS,
        max.saturating_sub(anchor_count(path)),
    );
    let mut subs = Vec::with_capacity(path.len());
    for (si, (sp, segs)) in path.iter().zip(&tables).enumerate() {
        if amp == 0.0 {
            subs.push(split_evenly(sp, segs, spacing));
            continue;
        }
        let mut pts = Vec::new();
        for Measured { c, len, .. } in segs {
            let k = pieces(len.total(), spacing, MAX_ROUGHEN_POINTS);
            for j in 0..k {
                pts.push(cubic_at(c, len.t(len.total() * j as f64 / k as f64)));
            }
        }
        if !sp.closed
            && let Some(l) = sp.anchors.last()
        {
            pts.push(l.p);
        }
        if pts.is_empty() {
            pts.extend(sp.anchors.iter().map(|a| a.p));
        }
        for (k, q) in pts.iter_mut().enumerate() {
            q.x += amp * noise(seed, si as u64, k as u64, 1);
            q.y += amp * noise(seed, si as u64, k as u64, 2);
        }
        subs.push(if smooth {
            catmull_rom(&pts, sp.closed)
        } else {
            polyline(&pts, sp.closed)
        });
    }
    subs
}

/// `sp` with each segment cut into pieces about `spacing` long, at equal
/// lengths along it: more anchors, the same outline.
fn split_evenly(sp: &SubPath, segs: &[Measured], spacing: f64) -> SubPath {
    let mut res: Vec<Anchor> = Vec::with_capacity(sp.anchors.len());
    let mut pending_in: Option<P> = None;
    for (i, a) in sp.anchors.iter().enumerate() {
        res.push(Anchor {
            p: a.p,
            h_in: pending_in.take().unwrap_or(a.h_in),
            h_out: a.h_out,
        });
        // (Segment `i` starts at anchor `i`.)
        let Some(Measured { c, len, line }) = segs.get(i) else {
            continue;
        };
        let total = len.total();
        let k = pieces(total, spacing, MAX_ROUGHEN_POINTS);
        if k < 2 || !(total.is_finite() && total > 1e-9) {
            continue;
        }
        if *line {
            res.extend((1..k).map(|j| Anchor::corner(c[0].lerp(c[3], j as f64 / k as f64))));
            continue;
        }
        let at = |j: usize| match j {
            0 => 0.0,
            j if j == k => 1.0,
            j => len.t(total * j as f64 / k as f64),
        };
        for j in 0..k {
            let sub = subsegment(c, at(j), at(j + 1));
            if let Some(last) = res.last_mut() {
                last.h_out = sub[1];
            }
            if j + 1 < k {
                res.push(Anchor {
                    p: sub[3],
                    h_in: sub[2],
                    h_out: sub[3],
                });
            } else {
                pending_in = Some(sub[2]);
            }
        }
    }
    if let Some(h) = pending_in
        && sp.closed
        && let Some(first) = res.first_mut()
    {
        first.h_in = h;
    }
    SubPath {
        anchors: res,
        closed: sp.closed,
    }
}

/// Tweak: anchors and handles moved at random.
fn tweak(
    path: &BezPath,
    b: Bounds,
    h: f64,
    v: f64,
    relative: bool,
    which: [bool; 3],
    seed: u64,
) -> BezPath {
    let (h, v) = (finite(h, 0.0), finite(v, 0.0));
    let (ah, av) = if relative {
        (h / 100.0 * b.width().abs(), v / 100.0 * b.height().abs())
    } else {
        (h, v)
    };
    let [anchors, ins, outs] = which;
    let mut out = path.clone();
    for (si, sp) in out.iter_mut().enumerate() {
        for (ai, an) in sp.anchors.iter_mut().enumerate() {
            let key = ((si as u64) << 32) | ai as u64;
            let d = |c: u64| P::new(ah * noise(seed, key, c, 1), av * noise(seed, key, c, 2));
            let (mut p, mut hi, mut ho) = (an.p, an.h_in, an.h_out);
            if anchors {
                let dp = d(0);
                p = p + dp;
                hi = hi + dp;
                ho = ho + dp;
            }
            if ins {
                hi = hi + d(1);
            }
            if outs {
                ho = ho + d(2);
            }
            *an = Anchor {
                p,
                h_in: hi,
                h_out: ho,
            };
        }
    }
    out
}

/// Twist: a turn that's strongest at the centre and fades to nothing at the
/// circle round the bounds, clockwise on the page for a positive angle. Its
/// handles follow the way the turn takes the curve at their point, so the
/// pieces either side of a join leave it in one direction.
fn twist(path: &BezPath, b: Bounds, angle: f64, max: usize) -> BezPath {
    let ang = finite(angle, 0.0).clamp(-3600.0, 3600.0).to_radians();
    if ang == 0.0 {
        return path.clone();
    }
    let c = b.center();
    let r = diag(b) / 2.0;
    let f = move |q: P| {
        let d = q - c;
        let t = (1.0 - d.len() / r).max(0.0);
        // y runs down, so a positive turn is clockwise on the page.
        let a = ang * t;
        if a == 0.0 {
            return q;
        }
        let (s, co) = a.sin_cos();
        c + d.rotate(co, s)
    };
    let piece = (r / 8.0).min(r / (1.0 + ang.abs() * 2.0));
    map_pieces(path, piece, max, &f, |p, h| {
        let v = h - p;
        if !v.len().is_finite() {
            return f(p);
        }
        let d = p - c;
        let length = d.len();
        let radial = if length > 0.0 {
            (d * (1.0 / length)).dot(v)
        } else {
            0.0
        };
        // The turn stops at the circle: there it has one slope going in,
        // and none going out.
        let on_circle = (length - r).abs() <= 8.0 * f64::EPSILON * r;
        let inside = if on_circle { radial < 0.0 } else { length < r };
        let gradient = if inside { -ang / r * radial } else { 0.0 };
        let tangent = if gradient == 0.0 {
            v
        } else {
            v + P::new(-d.y, d.x) * gradient
        };
        let a = ang * (1.0 - length / r).max(0.0);
        let (s, co) = a.sin_cos();
        f(p) + tangent.rotate(co, s)
    })
}

/// Unit normal of cubic `c` at `t`: to the left of the way it goes.
fn normal_at(c: &[P; 4], t: f64) -> P {
    let eps = 1e-4;
    let mut d = cubic_at(c, (t + eps).min(1.0)) - cubic_at(c, (t - eps).max(0.0));
    if d.len() < 1e-12 {
        d = c[3] - c[0];
    }
    let len = d.len();
    if len < 1e-12 {
        P::new(0.0, 0.0)
    } else {
        P::new(d.y / len, -d.x / len)
    }
}

/// A Zig Zag ridge: where it is, the way the path goes there, and how far
/// along the path the ridges before and after it are (nothing at an open
/// path's ends).
struct Ridge {
    p: P,
    dir: P,
    gap_in: f64,
    gap_out: f64,
}

/// Zig Zag: `ridges` more points on each segment, evenly spaced along its
/// length and pushed to one side and the other in turn. Corner points join
/// them with straight lines. Smooth points make a wave: every peak and
/// valley is a smooth point whose handles run along the path, a third of
/// the way to the next ridge. Where `ridges` would make more than `max`
/// anchors, each segment gets as many as fit.
fn zig_zag(
    path: &BezPath,
    b: Bounds,
    size: f64,
    relative: bool,
    ridges: usize,
    smooth: bool,
    max: usize,
) -> BezPath {
    let size = finite(size, 0.0).clamp(-1e4, 1e4);
    let amp = if relative {
        size / 100.0 * mean_size(b)
    } else {
        size
    };
    // Each segment makes `ridges + 1` points, and an open path's end one more.
    let segs: usize = path.iter().map(|sp| sp.segments().len()).sum();
    let ends: usize = path
        .iter()
        .filter(|sp| !sp.closed)
        .map(|sp| {
            if sp.segments().is_empty() {
                sp.anchors.len()
            } else {
                1
            }
        })
        .sum();
    let fit = (max.max(anchor_count(path)).saturating_sub(ends) / segs.max(1)).saturating_sub(1);
    let ridges = ridges.min(MAX_RIDGES).min(fit);
    let mut subs = Vec::with_capacity(path.len());
    for sp in path {
        let segs = measured(sp);
        let n = segs.len();
        let gap = |i: usize| segs[i].len.total() / (ridges + 1) as f64;
        let mut pts: Vec<Ridge> = Vec::new();
        let mut k = 0usize;
        for (i, Measured { c, len, .. }) in segs.iter().enumerate() {
            let step = gap(i);
            for j in 0..=ridges {
                let s = j as f64 / (ridges + 1) as f64;
                // Ridges are spaced by length, not by `t`.
                let t = if j > 0 && len.total() > 1e-9 {
                    len.t(s * len.total())
                } else {
                    s
                };
                let mut gap_in = step;
                let nrm = if j == 0 {
                    // At an anchor: between the normals of the segments meeting there.
                    let prev = if i > 0 {
                        Some(i - 1)
                    } else if sp.closed {
                        Some(n - 1)
                    } else {
                        None
                    };
                    gap_in = prev.map_or(0.0, gap);
                    let n1 = normal_at(c, 0.0);
                    match prev {
                        Some(pi) => {
                            let s = n1 + normal_at(&segs[pi].c, 1.0);
                            if s.len() > 1e-9 { s.norm() } else { n1 }
                        }
                        None => n1,
                    }
                } else {
                    normal_at(c, t)
                };
                let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                pts.push(Ridge {
                    p: cubic_at(c, t) + nrm * (amp * sign),
                    dir: P::new(-nrm.y, nrm.x),
                    gap_in,
                    gap_out: step,
                });
                k += 1;
            }
        }
        if !sp.closed {
            if let Some(Measured { c, .. }) = segs.last() {
                let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                let nrm = normal_at(c, 1.0);
                pts.push(Ridge {
                    p: c[3] + nrm * (amp * sign),
                    dir: P::new(-nrm.y, nrm.x),
                    gap_in: gap(n - 1),
                    gap_out: 0.0,
                });
            } else {
                let zero = P::new(0.0, 0.0);
                pts.extend(sp.anchors.iter().map(|a| Ridge {
                    p: a.p,
                    dir: zero,
                    gap_in: 0.0,
                    gap_out: 0.0,
                }));
            }
        }
        subs.push(if smooth {
            SubPath {
                anchors: pts
                    .iter()
                    .map(|r| Anchor {
                        p: r.p,
                        h_in: r.p - r.dir * (r.gap_in / 3.0),
                        h_out: r.p + r.dir * (r.gap_out / 3.0),
                    })
                    .collect(),
                closed: sp.closed,
            }
        } else {
            polyline(&pts.iter().map(|r| r.p).collect::<Vec<_>>(), sp.closed)
        });
    }
    subs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bezier;
    use crate::geom::affine_apply;

    fn square(s: f64) -> BezPath {
        vec![polyline(
            &[
                P::new(0.0, 0.0),
                P::new(s, 0.0),
                P::new(s, s),
                P::new(0.0, s),
            ],
            true,
        )]
    }

    fn line(len: f64) -> BezPath {
        vec![polyline(&[P::new(0.0, 0.0), P::new(len, 0.0)], false)]
    }

    fn circle(r: f64) -> BezPath {
        bezier::ellipse(P::new(-r, -r), P::new(r, r))
    }

    fn run(e: Effect, path: &BezPath) -> BezPath {
        e.apply(path, bezier::bounds(path), MAX_ANCHORS)
    }

    fn near(a: P, b: P) -> bool {
        a.dist(b) < 1e-6
    }

    /// How far `q` is from the outline of the square of side `s`.
    fn off_square(q: P, s: f64) -> f64 {
        let inside = q.x.min(q.y).min(s - q.x).min(s - q.y);
        if inside >= 0.0 {
            inside
        } else {
            let (dx, dy) = (
                (q.x - q.x.clamp(0.0, s)).abs(),
                (q.y - q.y.clamp(0.0, s)).abs(),
            );
            dx.hypot(dy)
        }
    }

    #[test]
    fn every_effect_reads_back_what_it_wrote() {
        let mut all: Vec<Effect> = Kind::ALL.iter().map(|k| k.default_effect()).collect();
        all.extend([
            Effect::FreeDistort {
                corners: [
                    P::new(-0.25, 0.1),
                    P::new(1.5, 0.0),
                    P::new(1.0, 1.0),
                    P::new(0.125, 0.9),
                ],
            },
            Effect::PuckerBloat { amount: -37.5 },
            Effect::Roughen {
                size: 12.5,
                relative: false,
                detail: 2.5,
                smooth: false,
                seed: 7,
            },
            Effect::Transform(Transform {
                scale_h: 80.0,
                scale_v: 125.0,
                move_h: 30.0,
                move_v: -12.5,
                rotate: 30.0,
                copies: 11,
                reflect_x: true,
                reflect_y: false,
                reference: 6,
                random: true,
                seed: 3,
            }),
            Effect::Tweak {
                h: 3.0,
                v: 0.0,
                relative: false,
                anchors: false,
                ins: true,
                outs: false,
                seed: 9,
            },
            Effect::Twist { angle: -45.0 },
            Effect::ZigZag {
                size: 7.5,
                relative: true,
                ridges: 9,
                smooth: false,
            },
        ]);
        for e in all {
            assert_eq!(Effect::read(&e.text()), Some(e), "{}", e.text());
        }
    }

    #[test]
    fn text_that_is_not_an_effect_is_none_and_missing_settings_are_the_defaults() {
        assert_eq!(Effect::read(""), None);
        assert_eq!(Effect::read("wobble size=3"), None);
        assert_eq!(Effect::read("twist"), Some(Kind::Twist.default_effect()));
        assert_eq!(
            Effect::read("zig-zag size=nan ridges=many"),
            Some(Kind::ZigZag.default_effect())
        );
        // Settings past what the effect takes are brought within it.
        assert_eq!(
            Effect::read("pucker-bloat amount=900"),
            Some(Effect::PuckerBloat { amount: 200.0 })
        );
        let Some(Effect::Transform(t)) = Effect::read("transform copies=5000000 reference=40")
        else {
            panic!("a transform");
        };
        assert_eq!((t.copies, t.reference), (MAX_COPIES, 8));
    }

    #[test]
    fn effects_that_do_nothing_say_so_and_leave_the_path() {
        let sq = square(100.0);
        for k in [
            Kind::FreeDistort,
            Kind::PuckerBloat,
            Kind::Transform,
            Kind::Twist,
        ] {
            let e = k.default_effect();
            assert!(e.is_identity(), "{k:?}");
            let out = run(e, &sq);
            for a in out.iter().flat_map(|sp| &sp.anchors) {
                assert!(
                    off_square(a.p, 100.0) < 1e-9,
                    "{k:?} moved a point to {:?}",
                    a.p
                );
            }
            assert_eq!(bezier::bounds(&out).width(), 100.0);
        }
        assert!(!Kind::Roughen.default_effect().is_identity());
        assert!(!Kind::ZigZag.default_effect().is_identity());
    }

    #[test]
    fn free_distort_takes_the_corners_where_they_are_dragged() {
        let sq = square(100.0);
        let mut corners = UNIT_BOX;
        corners[1] = P::new(1.5, -0.25);
        let out = run(Effect::FreeDistort { corners }, &sq);
        let pts: Vec<P> = out[0].anchors.iter().map(|a| a.p).collect();
        assert!(
            pts.iter().any(|&p| near(p, P::new(150.0, -25.0))),
            "the dragged corner"
        );
        assert!(pts.iter().any(|&p| near(p, P::new(0.0, 0.0))));
        assert!(pts.iter().any(|&p| near(p, P::new(100.0, 100.0))));
        assert!(pts.iter().any(|&p| near(p, P::new(0.0, 100.0))));
        // The sides stay straight: every point is on a side of the new box.
        let quad = [
            P::new(0.0, 0.0),
            P::new(150.0, -25.0),
            P::new(100.0, 100.0),
            P::new(0.0, 100.0),
        ];
        let off = |q: P| {
            (0..4)
                .map(|k| {
                    let (a, b) = (quad[k], quad[(k + 1) % 4]);
                    let d = b - a;
                    let t = ((q - a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                    q.dist(a + d * t)
                })
                .fold(f64::INFINITY, f64::min)
        };
        assert!(out[0].anchors.len() > 4);
        for a in &out[0].anchors {
            assert!(
                off(a.p) < 1e-9 && off(a.h_in) < 1e-9 && off(a.h_out) < 1e-9,
                "{a:?}"
            );
        }
    }

    #[test]
    fn bloat_pulls_the_anchors_in_and_bulges_the_sides_out() {
        let sq = square(100.0);
        let out = run(Effect::PuckerBloat { amount: 50.0 }, &sq);
        assert_eq!(out[0].anchors.len(), 4);
        assert!(near(out[0].anchors[0].p, P::new(12.5, 12.5)));
        let b = bezier::bounds(&out);
        assert!(
            b.min.y < 0.0 && b.max.x > 100.0,
            "the sides bulge past the square: {b:?}"
        );
        // Pucker does the reverse: points out, sides in.
        let out = run(Effect::PuckerBloat { amount: -50.0 }, &sq);
        assert!(near(out[0].anchors[0].p, P::new(-12.5, -12.5)));
        let top = bezier::cubic_at(&out[0].cubic(0, 1), 0.5);
        assert!(top.y > 0.0, "the top side is drawn in: {top:?}");
    }

    #[test]
    fn zig_zag_puts_evenly_spaced_ridges_either_side_of_the_path() {
        let out = run(
            Effect::ZigZag {
                size: 5.0,
                relative: false,
                ridges: 3,
                smooth: false,
            },
            &line(100.0),
        );
        let pts: Vec<P> = out[0].anchors.iter().map(|a| a.p).collect();
        assert_eq!(pts.len(), 5);
        assert!(!out[0].closed);
        for (k, p) in pts.iter().enumerate() {
            assert!((p.x - 25.0 * k as f64).abs() < 1e-6, "{p:?}");
            assert!((p.y.abs() - 5.0).abs() < 1e-9, "{p:?}");
            if k > 0 {
                assert!(p.y * pts[k - 1].y < 0.0, "ridges alternate");
            }
        }
        assert!(out[0].anchors.iter().all(|a| !a.has_handles()));
        // Smooth: a wave, each ridge's handles along the path, a third of the way to the next.
        let out = run(
            Effect::ZigZag {
                size: 5.0,
                relative: false,
                ridges: 3,
                smooth: true,
            },
            &line(100.0),
        );
        let a = out[0].anchors[2];
        assert!(
            near(a.h_in, a.p - P::new(25.0 / 3.0, 0.0))
                || near(a.h_in, a.p + P::new(25.0 / 3.0, 0.0))
        );
        assert!(a.is_smooth());
        // A closed path: `ridges + 1` points a segment.
        let out = run(Kind::ZigZag.default_effect(), &square(100.0));
        assert_eq!(out[0].anchors.len(), 20);
        assert!(out[0].closed);
    }

    #[test]
    fn zig_zag_relative_size_is_a_share_of_the_bounds() {
        let sq = square(200.0);
        let out = run(
            Effect::ZigZag {
                size: 5.0,
                relative: true,
                ridges: 1,
                smooth: false,
            },
            &sq,
        );
        // The ridge in the middle of the top side is 5 % of 200 off it.
        let mid = out[0].anchors[1].p;
        assert!(
            (mid.x - 100.0).abs() < 1e-6 && (mid.y.abs() - 10.0).abs() < 1e-6,
            "{mid:?}"
        );
    }

    #[test]
    fn roughen_at_no_size_adds_points_and_keeps_the_outline() {
        let sq = square(100.0);
        let e = Effect::Roughen {
            size: 0.0,
            relative: true,
            detail: 4.0,
            smooth: true,
            seed: 0,
        };
        let out = run(e, &sq);
        // 4 points to the centimetre: every 25 units, so 4 pieces a side.
        assert_eq!(out[0].anchors.len(), 16);
        for a in &out[0].anchors {
            assert!(off_square(a.p, 100.0) < 1e-9, "{:?}", a.p);
            assert!(!a.has_handles());
        }
        // A curve's pieces lie on the curve, evenly along it.
        let c = circle(50.0);
        let out = run(e, &c);
        assert!(out[0].anchors.len() > 8);
        for sp in &out {
            for (a, z) in sp.segments() {
                for q in bezier::sample(&sp.cubic(a, z), 8) {
                    assert!((q.len() - 50.0).abs() < 0.05, "{q:?} is off the circle");
                }
            }
            let gaps: Vec<f64> = sp
                .segments()
                .iter()
                .map(|&(a, z)| sp.anchors[a].p.dist(sp.anchors[z].p))
                .collect();
            let (lo, hi) = gaps
                .iter()
                .fold((f64::MAX, 0.0f64), |(lo, hi), &g| (lo.min(g), hi.max(g)));
            assert!(hi / lo < 1.02, "even pieces: {lo} to {hi}");
        }
    }

    #[test]
    fn roughen_moves_points_by_no_more_than_its_size_the_same_way_each_time() {
        let sq = square(100.0);
        let e = |seed| Effect::Roughen {
            size: 3.0,
            relative: false,
            detail: 4.0,
            smooth: false,
            seed,
        };
        let out = run(e(1), &sq);
        assert_eq!(out[0].anchors.len(), 16);
        let mut moved = 0;
        for a in &out[0].anchors {
            let d = off_square(a.p, 100.0);
            assert!(d <= 3.0 * std::f64::consts::SQRT_2 + 1e-9, "{:?}", a.p);
            moved += usize::from(d > 1e-6);
        }
        assert!(moved > 8);
        assert_eq!(run(e(1), &sq), out, "the same on every redraw");
        assert_ne!(run(e(2), &sq), out, "another seed, another roughening");
        assert_ne!(
            run(e(1).for_object(1), &sq),
            out,
            "and another object's differs"
        );
        // Smooth points: every point has handles.
        let out = run(
            Effect::Roughen {
                size: 3.0,
                relative: false,
                detail: 4.0,
                smooth: true,
                seed: 1,
            },
            &sq,
        );
        assert!(out[0].anchors.iter().all(|a| a.has_handles()));
    }

    #[test]
    fn twist_turns_the_middle_and_leaves_the_bounds_corners() {
        let sq = square(100.0);
        let out = run(Effect::Twist { angle: 90.0 }, &sq);
        let pts: Vec<P> = out[0].anchors.iter().map(|a| a.p).collect();
        for corner in [
            P::new(0.0, 0.0),
            P::new(100.0, 0.0),
            P::new(100.0, 100.0),
            P::new(0.0, 100.0),
        ] {
            assert!(pts.iter().any(|&p| near(p, corner)), "{corner:?} stays");
        }
        // The middle of the top side is 50 from the centre, the circle's
        // radius 70.7: it turns by (1 − 50/70.7) of 90°, clockwise (to the right).
        let turn = (90.0 * (1.0 - 50.0 / (50.0 * std::f64::consts::SQRT_2))).to_radians();
        let want = P::new(50.0, 50.0) + P::new(0.0, -50.0).rotate(turn.cos(), turn.sin());
        assert!(want.x > 50.0, "clockwise on the page");
        assert!(
            pts.iter().any(|&p| p.dist(want) < 1e-6),
            "{want:?} among {pts:?}"
        );
    }

    #[test]
    fn twisted_curves_leave_each_join_in_one_direction() {
        let out = run(Effect::Twist { angle: 120.0 }, &circle(50.0));
        // (A circle about the centre of the turn stays a circle.)
        for sp in &out {
            for (a, z) in sp.segments() {
                for q in bezier::sample(&sp.cubic(a, z), 8) {
                    assert!((q.len() - 50.0).abs() < 0.2, "{q:?}");
                }
            }
        }
        let out = run(Effect::Twist { angle: 120.0 }, &square(100.0));
        let n = out[0].anchors.len();
        assert!(n > 4);
        let smooth = out[0].anchors.iter().filter(|a| a.is_smooth()).count();
        assert!(
            smooth >= n - 4,
            "only the square's corners are corners: {smooth} of {n}"
        );
    }

    #[test]
    fn tweak_moves_what_it_is_told_to() {
        let c = circle(50.0);
        let only = |anchors, ins, outs| Effect::Tweak {
            h: 10.0,
            v: 10.0,
            relative: false,
            anchors,
            ins,
            outs,
            seed: 4,
        };
        let out = run(only(false, true, true), &c);
        for (a, b) in out[0].anchors.iter().zip(&c[0].anchors) {
            assert_eq!(a.p, b.p);
            assert!(a.h_in != b.h_in && a.h_out != b.h_out);
            assert!(a.h_in.dist(b.h_in) <= 10.0 * std::f64::consts::SQRT_2);
        }
        // Anchors alone: each takes its handles along.
        let out = run(only(true, false, false), &c);
        for (a, b) in out[0].anchors.iter().zip(&c[0].anchors) {
            assert!(a.p != b.p);
            assert!(near(a.h_in - a.p, b.h_in - b.p) && near(a.h_out - a.p, b.h_out - b.p));
        }
        assert!(only(false, false, false).is_identity());
    }

    #[test]
    fn transform_turns_scales_and_copies_about_its_reference_point() {
        let sq = square(100.0);
        let t = Transform {
            rotate: 90.0,
            ..Transform::default()
        };
        // Clockwise on the page: the top left corner goes to the top right.
        let m = t.affine(bezier::bounds(&sq));
        assert!(near(affine_apply(m, P::new(0.0, 0.0)), P::new(100.0, 0.0)));
        // Scale about the top left corner.
        let t = Transform {
            scale_h: 200.0,
            scale_v: 50.0,
            reference: 0,
            ..Transform::default()
        };
        let out = run(Effect::Transform(t), &sq);
        let b = bezier::bounds(&out);
        assert!(
            near(b.min, P::new(0.0, 0.0)) && near(b.max, P::new(200.0, 50.0)),
            "{b:?}"
        );
        // Reflect about the right edge.
        let t = Transform {
            reflect_x: true,
            reference: 5,
            ..Transform::default()
        };
        let b = bezier::bounds(&run(Effect::Transform(t), &sq));
        assert!(
            near(b.min, P::new(100.0, 0.0)) && near(b.max, P::new(200.0, 100.0)),
            "{b:?}"
        );
        // Copies: each from the last, the original kept.
        let t = Transform {
            move_h: 150.0,
            copies: 3,
            ..Transform::default()
        };
        let out = run(Effect::Transform(t), &sq);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0], sq[0]);
        assert!(near(out[3].anchors[0].p, P::new(450.0, 0.0)));
        // Random: a share of the move, the same each time.
        let t = Transform {
            move_h: 150.0,
            random: true,
            seed: 5,
            ..Transform::default()
        };
        let x = run(Effect::Transform(t), &sq)[0].anchors[0].p.x;
        assert!((0.0..=150.0).contains(&x) && x != 150.0, "{x}");
        assert_eq!(run(Effect::Transform(t), &sq)[0].anchors[0].p.x, x);
    }

    #[test]
    fn effects_stay_within_their_anchor_budget() {
        let sq = square(1000.0);
        let count = |e: Effect, max| anchor_count(&e.apply(&sq, bezier::bounds(&sq), max));
        assert!(
            count(
                Effect::ZigZag {
                    size: 5.0,
                    relative: false,
                    ridges: 100,
                    smooth: true
                },
                50
            ) <= 50
        );
        assert!(
            count(
                Effect::Roughen {
                    size: 1.0,
                    relative: false,
                    detail: 40.0,
                    smooth: true,
                    seed: 0
                },
                50
            ) <= 50
        );
        assert!(count(Effect::Twist { angle: 720.0 }, 50) <= 50);
        let mut corners = UNIT_BOX;
        corners[0] = P::new(0.2, 0.2);
        assert!(count(Effect::FreeDistort { corners }, 50) <= 50);
        let t = Transform {
            move_h: 10.0,
            copies: 1000,
            ..Transform::default()
        };
        assert!(count(Effect::Transform(t), 50) <= 50);
        // With no room at all the path keeps the anchors it has.
        assert_eq!(count(Effect::Twist { angle: 720.0 }, 0), 4);
    }

    #[test]
    fn an_effect_scaled_with_its_path_draws_the_same_shape() {
        let sq = square(100.0);
        let big = bezier::transform(&sq, [3.0, 0.0, 0.0, 3.0, 0.0, 0.0]);
        for e in [
            Effect::ZigZag {
                size: 5.0,
                relative: false,
                ridges: 3,
                smooth: true,
            },
            Effect::Roughen {
                size: 2.0,
                relative: false,
                detail: 4.0,
                smooth: false,
                seed: 2,
            },
            Effect::Tweak {
                h: 4.0,
                v: 2.0,
                relative: false,
                anchors: true,
                ins: true,
                outs: true,
                seed: 2,
            },
            Effect::Transform(Transform {
                move_h: 20.0,
                move_v: 5.0,
                rotate: 15.0,
                copies: 2,
                ..Transform::default()
            }),
            Effect::Twist { angle: 40.0 },
            Effect::PuckerBloat { amount: 30.0 },
        ] {
            let want = bezier::transform(&run(e, &sq), [3.0, 0.0, 0.0, 3.0, 0.0, 0.0]);
            let got = run(e.scaled(3.0), &big);
            assert_eq!(got.len(), want.len(), "{e:?}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.anchors.len(), w.anchors.len(), "{e:?}");
                for (a, b) in g.anchors.iter().zip(&w.anchors) {
                    assert!(
                        a.p.dist(b.p) < 1e-6
                            && a.h_in.dist(b.h_in) < 1e-6
                            && a.h_out.dist(b.h_out) < 1e-6,
                        "{e:?}: {a:?} {b:?}"
                    );
                }
            }
            assert_eq!(e.scaled(3.0).scaled(1.0 / 3.0).kind(), e.kind());
        }
    }

    #[test]
    fn nothing_to_distort_is_left_alone() {
        let empty: BezPath = Vec::new();
        let dot = vec![polyline(&[P::new(5.0, 5.0)], false)];
        for k in Kind::ALL {
            let e = k.default_effect();
            assert!(e.apply(&empty, Bounds::empty(), MAX_ANCHORS).is_empty());
            let out = e.apply(&dot, bezier::bounds(&dot), MAX_ANCHORS);
            assert!(
                out.iter()
                    .flat_map(|sp| &sp.anchors)
                    .all(|a| a.p.x.is_finite() && a.p.y.is_finite()),
                "{k:?}"
            );
        }
    }
}
