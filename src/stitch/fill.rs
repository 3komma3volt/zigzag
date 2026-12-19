//! Tatami fill: parallel rows at an angle, split into monotone sections that
//! can each be sewn back-and-forth without leaving the shape.
//!
//! The approach follows the classic scanline method also used by Ink/Stitch:
//! rotate the shape so rows are horizontal, intersect each row with the
//! outline (honoring the fill rule), group row intervals into sections, then
//! stitch each section boustrophedon with staggered needle penetrations.

use crate::geom::{FillRule, P, Polyline};

mod texture;
pub(super) use texture::noise;
pub use texture::{FeatherPosition, FeatherSide, Texture};

#[derive(Clone, Debug)]
pub struct FillParams {
    /// Row direction, radians.
    pub angle: f64,
    /// Distance between rows, units.
    pub spacing: f64,
    /// Max stitch length along a row, units.
    pub len: f64,
    /// Shrink each row end by this much (for underlay), units.
    pub inset: f64,
    /// Extend each row end by this much (pull compensation), units.
    pub pull: f64,
    /// Stagger, variation and row ends for the top stitching.
    pub texture: Texture,
    /// Sew rows from the bottom up (for caps: push puckering away from the brim seam).
    pub bottom_up: bool,
    /// No stitch shorter than this, units. Where rows are closer together
    /// than that, the turn at each row's end would be too short a stitch:
    /// rows at least half of it apart are sewn one after the next, each
    /// row that starts too near where the last ended starting a little
    /// way in, far enough for the turn (see [`FillParams::passes`]);
    /// closer ones are sewn every third (or fourth…) row one way and the
    /// rows between on the way back: the same needle points, with turns
    /// three (or four…) rows long.
    pub min_stitch: f64,
    /// The point the rows, and the needle points along them, are laid out
    /// from (see [`crate::svg::Shape::origin`]): shapes with one origin
    /// and the same settings line up; a shape moved with its origin is
    /// sewn as it was.
    pub origin: P,
    /// A patterned fill (Program Split): the needle also goes down
    /// wherever a row crosses one of this motif's lines, tiled from
    /// `origin` (see [`crate::stitch::motif`]).
    pub pattern: Option<crate::stitch::motif::Motif>,
    /// No needle points but the pattern's, and those it takes to keep
    /// every stitch within `len` where the pattern leaves a gap. What it
    /// holds is an ordinary fill's longest stitch, units: where the
    /// pattern gives no needle point at all (its lines run along the rows,
    /// or it doesn't fit), there's nothing to stand out, and the fill is
    /// sewn as an ordinary one, no stitch longer than that.
    pub pattern_only: Option<f64>,
    /// A fill that fades, −1 to 1 (0: not at all): the rows open up across
    /// the shape, from `spacing` apart on the side they start from to
    /// none at all on the far side at 1, the stitching thinning out to
    /// bare cloth (what other programs call a gradient fill or accordion
    /// spacing). Negative: from the far side to the near one. The rows
    /// are laid out from the shape's own edge then, not from `origin`,
    /// and `pattern` is left out (its points are worked out for rows on
    /// the grid).
    pub fade: f64,
}

impl FillParams {
    /// How many passes the rows are sewn in: one, row after row, where
    /// they're at least half the shortest stitch apart (a turn too short
    /// is made long enough by starting the next row a little way in: by
    /// under the pull compensation that takes rows past the outline, on
    /// the usual settings, so it still reaches it); for rows closer than
    /// that, as many as it takes for a turn to be long enough. (Passes end
    /// where they began, so a fill in passes isn't sewn toward its end
    /// point, and the planner cuts more.)
    pub fn passes(&self) -> usize {
        if self.spacing > 0.0 && self.min_stitch > 2.0 * self.spacing {
            (self.min_stitch / self.spacing).ceil() as usize
        } else {
            1
        }
    }
}

/// How much of the full stitching is left `t` of the way across a fill that
/// fades by `fade` (see [`FillParams::fade`]): 1 where it's whole, easing
/// down to `1 - fade` at the open side.
pub fn fade_density(fade: f64, t: f64) -> f64 {
    let u = if fade < 0.0 { 1.0 - t } else { t }.clamp(0.0, 1.0);
    1.0 - fade.abs().min(1.0) * u * u * (3.0 - 2.0 * u)
}

/// The rows' numbers and places between `ymin` and `ymax` (across the
/// rows): on a grid from the origin, or for a fill that fades, wherever
/// the stitching so far adds up to another row's worth.
fn row_lines(p: &FillParams, ymin: f64, ymax: f64) -> Vec<(i64, f64)> {
    if p.fade == 0.0 || ymax - ymin <= p.spacing {
        let k_lo = (ymin / p.spacing - 0.5).ceil() as i64;
        let k_hi = (ymax / p.spacing - 0.5).floor() as i64;
        return (k_lo..=k_hi)
            .map(|k| (k, (k as f64 + 0.5) * p.spacing))
            .collect();
    }
    let h = ymax - ymin;
    // Fine enough that no step holds more than a fraction of a row.
    let steps = ((h / p.spacing * 8.0).ceil() as usize).clamp(64, 100_000);
    let dt = 1.0 / steps as f64;
    let mut lines = Vec::new();
    let (mut sum, mut want) = (0.0, 0.5);
    for i in 0..steps {
        let d = fade_density(p.fade, (i as f64 + 0.5) * dt);
        let add = d * dt * h / p.spacing;
        while add > 0.0 && sum + add >= want {
            let t = (i as f64 + (want - sum) / add) * dt;
            lines.push((lines.len() as i64, ymin + t * h));
            want += 1.0;
        }
        sum += add;
    }
    lines
}

struct Edge {
    y0: f64,
    y1: f64,
    x0: f64,
    dxdy: f64,
    dir: i32,
}

struct Row {
    k: i64,
    y: f64,
    xa: f64,
    xb: f64,
    /// The row's ends before pull or outside feather widens them. Only
    /// the body of the row decides which rows it lies over.
    ra: f64,
    rb: f64,
    /// A stitch straight from the row before's end to this one's start
    /// would leave the shape (the ends are far apart along a slanting or
    /// wavy edge): the way between them is along the rows instead.
    dogleg: bool,
}

/// Returns one stitched polyline per section, in original coordinates.
pub fn tatami(rings: &[Polyline], rule: FillRule, p: &FillParams) -> Vec<Polyline> {
    sections_sewn(rings, rule, p, None).0
}

/// As [`tatami`], but finishing at `exit` (a point on the outline): the
/// section nearest it is sewn toward it, its last row ending on the side
/// the exit is. Where the exit is partway along that section, the section
/// is sewn in two halves, each from its far end toward the exit (the
/// thread taken from the end of the first to the far end of the second
/// under the rows of the second, still to be sewn), so neither half has
/// to be left by a line across rows already sewn (as Ink/Stitch's fill
/// finishes at its ending point).
///
/// Returns the sections and how many of them, at the end of the list, are
/// sewn toward the exit: those are to be sewn as they are, not turned
/// round. (None are when the rows are sewn in passes: see `min_stitch`.)
pub fn tatami_toward(
    rings: &[Polyline],
    rule: FillRule,
    p: &FillParams,
    exit: P,
) -> (Vec<Polyline>, usize) {
    sections_sewn(rings, rule, p, Some(exit))
}

fn sections_sewn(
    rings: &[Polyline],
    rule: FillRule,
    p: &FillParams,
    exit: Option<P>,
) -> (Vec<Polyline>, usize) {
    let (c, s) = ((-p.angle).cos(), (-p.angle).sin());
    let mut edges: Vec<Edge> = Vec::new();
    for ring in rings {
        let n = ring.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let a = (ring[i] - p.origin).rotate(c, s);
            let b = (ring[(i + 1) % n] - p.origin).rotate(c, s);
            if (a.y - b.y).abs() < 1e-9 {
                continue;
            }
            let (top, bot, dir) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
            edges.push(Edge {
                y0: top.y,
                y1: bot.y,
                x0: top.x,
                dxdy: (bot.x - top.x) / (bot.y - top.y),
                dir,
            });
        }
    }
    if edges.is_empty() {
        return (Vec::new(), 0);
    }
    edges.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));
    let ymin = edges[0].y0;
    let ymax = edges.iter().map(|e| e.y1).fold(f64::NEG_INFINITY, f64::max);

    // Rows sit on a grid laid out from the origin, so neighbouring shapes
    // with the same settings (and origin) line up.
    let lines = row_lines(p, ymin, ymax);
    let k_lo = lines.first().map_or(0, |l| l.0);
    let shrink = p.inset - p.pull;
    let outside = p.texture.feather_mm > 0.0 && p.texture.position == FeatherPosition::Outside;
    let min_row = (p.spacing * 0.5).max(3.0);

    let mut active: Vec<usize> = Vec::new();
    let mut next = 0usize;
    let mut xs: Vec<(f64, i32)> = Vec::new();
    let mut rows: Vec<Vec<Row>> = Vec::new(); // grouped per k
    // The edges crossing the gap between row k and the next, per k: what
    // decides whether a stitch joining the two rows stays inside.
    let mut gaps: Vec<Vec<usize>> = Vec::new();
    for &(k, y) in &lines {
        while next < edges.len() && edges[next].y0 <= y {
            active.push(next);
            next += 1;
        }
        if k > k_lo {
            // Still active from the row before, or starting by this one.
            gaps.push(active.clone());
        }
        active.retain(|&e| edges[e].y1 > y);
        xs.clear();
        xs.extend(active.iter().map(|&e| {
            let e = &edges[e];
            (e.x0 + (y - e.y0) * e.dxdy, e.dir)
        }));
        xs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut w = 0;
        let mut start = 0.0;
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for &(x, d) in &xs {
            let was = rule.inside(w);
            w += d;
            let now = rule.inside(w);
            if !was && now {
                start = x;
            } else if was && !now {
                spans.push((start, x));
            }
        }
        let mut ivs = Vec::new();
        for (i, &(a, b)) in spans.iter().enumerate() {
            // (Too narrow to sew is judged by the shape's own width:
            // widening the rows for pull doesn't make a sliver or a neck
            // sewable.)
            if b - a - 2.0 * p.inset < min_row {
                continue;
            }
            // Widened for pull, a row reaches past the outline, but not
            // across a gap to the next row on its line: across a notch or
            // a slit narrower than the two widenings and a pull's width of
            // cloth left between, each side takes half of what's over.
            let (lo, hi) = (a + p.inset, b - p.inset);
            let (left, right) = p.texture.ends(k, lo, hi, min_row.max(p.min_stitch));
            let (ra, rb) = if outside { (lo, hi) } else { (left, right) };
            let (mut xa, mut xb) = (left - p.pull, right + p.pull);
            // Outside tips leave a gap across a slit even with pull off.
            let margin = if outside { p.pull.max(min_row) } else { p.pull };
            let room = |gap: f64| ((gap - margin) * 0.5).max(0.0);
            if i > 0 {
                xa = xa.max(ra - room(a - spans[i - 1].1));
            }
            if let Some(n) = spans.get(i + 1) {
                xb = xb.min(rb + room(n.0 - b));
            }
            ivs.push(Row {
                k,
                y,
                xa,
                xb,
                ra,
                rb,
                dogleg: false,
            });
        }
        rows.push(ivs);
    }

    if p.bottom_up {
        rows.reverse();
    }

    // Rows in a section are joined end to end with a straight stitch. Only
    // continue a section if that stitch stays inside the shape; otherwise a
    // big jump in the row ends (a stem meeting a crossbar) would cut a corner.
    let (cb0, sb0) = (p.angle.cos(), p.angle.sin());
    // (From `last`'s end at `xb`, or at `xa`.)
    let joins_inside = |last: &Row, next: &Row, at_b: bool| -> bool {
        // Test an outside turn at the root of its tips. Testing at the
        // tips themselves would send the thread back down every row.
        let (x0, x1, inward) = if outside {
            let end = |r: &Row| if at_b { r.rb + p.pull } else { r.ra - p.pull };
            (end(last), end(next), if at_b { -1.0 } else { 1.0 })
        } else if at_b {
            (last.xb, next.xb, -1.0)
        } else {
            (last.xa, next.xa, 1.0)
        };
        // (From just inside the outline: rows widened for pull end past
        // it, where nothing is inside.)
        let eps = 1.0f64
            .min((last.xb - last.xa) * 0.25)
            .min((next.xb - next.xa) * 0.25)
            + (-shrink).max(0.0);
        let a = P::new(x0 + inward * eps, last.y);
        let b = P::new(x1 + inward * eps, next.y);
        let gap = (last.k - next.k)
            .abs()
            .eq(&1)
            .then(|| gaps.get((last.k.min(next.k) - k_lo) as usize))
            .flatten();
        (1..4).all(|k| {
            let q = a.lerp(b, k as f64 / 4.0);
            match gap {
                // The winding at q, from only the edges between the rows
                // (the outline can have thousands of points).
                Some(gap) => {
                    let mut w = 0;
                    for &e in gap {
                        let e = &edges[e];
                        if e.y0 <= q.y && q.y < e.y1 && e.x0 + (q.y - e.y0) * e.dxdy < q.x {
                            w += e.dir;
                        }
                    }
                    rule.inside(w)
                }
                None => crate::geom::point_inside(rings, rule, q.rotate(cb0, sb0) + p.origin),
            }
        })
    };
    let connects_inside = |section: &[Row], next: &Row| -> bool {
        // Last row runs forward (ends at xb) when the section has an odd row count.
        joins_inside(section.last().unwrap(), next, section.len() % 2 == 1)
    };

    // The rows are sewn one after the next (not in passes: see `min_stitch`).
    let one_pass = p.passes() == 1;

    // Group intervals into sections: an interval continues a section when it is
    // the only overlap of that section's last interval (and vice versa).
    let mut sections: Vec<Vec<Row>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for ivs in rows {
        if ivs.is_empty() {
            open.clear();
            continue;
        }
        let mut hits = vec![0u32; open.len()];
        let cands: Vec<Vec<usize>> = ivs
            .iter()
            .map(|iv| {
                let c: Vec<usize> = open
                    .iter()
                    .enumerate()
                    .filter(|(_, si)| {
                        let last = sections[**si].last().unwrap();
                        last.ra < iv.rb && iv.ra < last.rb
                    })
                    .map(|(i, _)| i)
                    .collect();
                for &i in &c {
                    hits[i] += 1;
                }
                c
            })
            .collect();
        let mut new_open = Vec::with_capacity(ivs.len());
        for (mut iv, c) in ivs.into_iter().zip(cands) {
            if c.len() == 1 && hits[c[0]] == 1 {
                // The one row over the one row before: the same section.
                // Where a stitch between their ends would cut a corner (a
                // stem meeting a crossbar, a row at a wavy edge), the two
                // are joined along the rows (see `dogleg`). A row split
                // off there would be a section of its own, a row or two
                // sewn after the rest, with the thread taken to it across
                // rows already sewn. (Rows sewn in passes go by the old
                // way: their turns skip rows.)
                let inside = connects_inside(&sections[open[c[0]]], &iv);
                if inside || one_pass {
                    iv.dogleg = !inside;
                    sections[open[c[0]]].push(iv);
                    new_open.push(open[c[0]]);
                    continue;
                }
            }
            {
                sections.push(vec![iv]);
                new_open.push(sections.len() - 1);
            }
        }
        open = new_open;
    }

    // Each section with whether its first row is sewn from `xb` (sewn
    // toward an exit, a section is turned so its last row ends nearest it).
    let mut sections: Vec<(Vec<Row>, bool)> = sections.into_iter().map(|s| (s, false)).collect();
    let mut toward = 0;
    if let Some(exit) = exit
        && one_pass
    {
        let e = (exit - p.origin).rotate(c, s);
        // The row nearest the exit, and its section.
        let near = sections
            .iter()
            .enumerate()
            .flat_map(|(si, (rows, _))| {
                rows.iter().enumerate().map(move |(ri, r)| {
                    let dx = if e.x < r.xa {
                        r.xa - e.x
                    } else if e.x > r.xb {
                        e.x - r.xb
                    } else {
                        0.0
                    };
                    (si, ri, dx.hypot(e.y - r.y))
                })
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((si, ri, _)) = near {
            let (mut rows, _) = sections.remove(si);
            let n = rows.len();
            // Rows from an end of the section to the exit's: past these
            // few, a section is sewn in halves (a line to the exit over
            // that many rows is hidden enough, and a half that short would
            // be a cut or a hop more for nothing).
            const FEW: usize = 3;
            let mut parts: Vec<Vec<Row>> = Vec::new();
            if ri <= FEW || n - 1 - ri <= FEW {
                if ri * 2 < n {
                    rows.reverse();
                }
                parts.push(rows);
            } else {
                let mut second = rows.split_off(ri + 1);
                second.reverse();
                parts.push(rows);
                parts.push(second);
            }
            for mut rows in parts {
                // Its last row ends on the exit's side.
                let last = &rows[rows.len() - 1];
                let want_b = (e.x - last.xb).abs() < (e.x - last.xa).abs();
                let flip = ((rows.len() - 1) % 2 == 0) != want_b;
                // Which joins between its rows go round a corner, for
                // the sides they're now made on.
                for i in 1..rows.len() {
                    let at_b = ((i - 1) % 2 == 0) != flip;
                    rows[i].dogleg = !joins_inside(&rows[i - 1], &rows[i], at_b);
                }
                sections.push((rows, flip));
                toward += 1;
            }
        }
    }

    let (cb, sb) = (p.angle.cos(), p.angle.sin());
    // A patterned fill's needle points, row by row (in the turned frame).
    let crossings = p
        .pattern
        .as_ref()
        .filter(|_| p.fade == 0.0)
        .map(|m| m.crossings(rings, p.origin, p.angle, p.spacing))
        .unwrap_or_default();
    // (Only the pattern's, and it has none: see `FillParams::pattern_only`.)
    let plain;
    let p = match p.pattern_only {
        Some(usual) if crossings.is_empty() && usual < p.len => {
            plain = FillParams { len: usual, ..p.clone() };
            &plain
        }
        _ => p,
    };
    let min_end = (p.len * 0.25).min(5.0).max(p.min_stitch);
    // Where a pattern point falls, the row's own points that near give way
    // (a stitch that short would blur it), and pattern points that near
    // each other count once.
    let clear = (p.len * 0.3).max(p.min_stitch);
    let no_crossings = Vec::new();
    let needles = |r: &Row| -> Vec<f64> {
        let lo = r.xa + min_end;
        let hi = r.xb - min_end;
        let only = p.pattern_only.is_some() && !crossings.is_empty();
        let regular = if only {
            Vec::new()
        } else {
            p.texture.needles(r.k, lo, hi, p.len, p.min_stitch)
        };
        let Some(xs) = crossings.get(&r.k).or(only.then_some(&no_crossings)) else {
            return regular;
        };
        let start = xs.partition_point(|&x| x < lo);
        let mut pat: Vec<f64> = Vec::new();
        for &x in &xs[start..] {
            if x > hi {
                break;
            }
            if pat.last().is_none_or(|&l| x - l >= p.min_stitch.max(1.0)) {
                pat.push(x);
            }
        }
        if only {
            let mut all = Vec::with_capacity(pat.len());
            let mut from = r.xa;
            for &x in &pat {
                p.texture.between(r.k, from, x, p.len, p.min_stitch, &mut all);
                all.push(x);
                from = x;
            }
            p.texture.between(r.k, from, r.xb, p.len, p.min_stitch, &mut all);
            return all;
        }
        if pat.is_empty() {
            return regular;
        }
        let mut all: Vec<f64> =
            Vec::with_capacity(regular.len() + pat.len());
        let mut pi = 0usize;
        for x in regular {
            while pi < pat.len() && pat[pi] < x {
                all.push(pat[pi]);
                pi += 1;
            }
            let too_close = (pi > 0 && (pat[pi - 1] - x).abs() < clear)
                || (pi < pat.len() && (pat[pi] - x).abs() < clear);
            if !too_close {
                all.push(x);
            }
        }
        all.extend_from_slice(&pat[pi..]);
        all
    };
    let sewn = sections
        .into_iter()
        .map(|(rows, flip)| {
            let mut pts: Polyline = Vec::with_capacity(rows.len() * 4);
            // The order the rows are sewn in: as they come, or in `skip`
            // passes of every `skip`th row, there and back.
            let skip = p.passes();
            let mut order: Vec<usize> = Vec::with_capacity(rows.len());
            for pass in 0..skip.min(rows.len()) {
                let at = order.len();
                order.extend((pass..rows.len()).step_by(skip));
                if pass % 2 == 1 {
                    order[at..].reverse();
                }
                // A pass begins beside the row the last one ended on: too
                // near. So it begins at its first row that's far enough,
                // comes back for the ones before, and goes on from there:
                // every turn is long enough.
                if pass > 0 {
                    let last = order[at - 1];
                    if let Some(j) = order[at..].iter().position(|k| k.abs_diff(last) >= skip) {
                        order[at..=at + j].reverse();
                    }
                }
            }
            // (The row sewn last: its place among the section's rows.)
            let mut last_row: Option<usize> = None;
            for (ri, &k) in order.iter().enumerate() {
                let r = &rows[k];
                let forward = (ri % 2 == 0) != flip;
                let (xs, xe) = if forward { (r.xa, r.xb) } else { (r.xb, r.xa) };
                let start = P::new(xs, r.y);
                let xs_row = needles(r);
                // (Which way along its line this row goes.)
                let dir = if xe >= xs { 1.0 } else { -1.0 };
                // A row starting too near where the last ended (rows closer
                // together than the shortest stitch, at an edge square to
                // them): it starts a little way in, just far enough for
                // the turn to be a stitch, where its row is long enough
                // and its first needle point is still a stitch beyond.
                let inward = pts.last().copied().and_then(|prev| {
                    if prev.dist(start) >= p.min_stitch {
                        return None;
                    }
                    let dy = (start.y - prev.y).abs();
                    let need = (p.min_stitch * p.min_stitch - dy * dy).max(0.0).sqrt();
                    // (A hundredth of a unit over: the turn still a
                    // stitch once the file rounds it, see `formats`.)
                    let t = (need - (start.x - prev.x) * dir).max(0.0) + 1e-2;
                    let moved = P::new(xs + dir * t, r.y);
                    let next = if dir > 0.0 { xs_row.first() } else { xs_row.last() }
                        .map_or(xe, |&x| x);
                    ((next - moved.x) * dir >= p.min_stitch
                        && t <= 0.25 * (xe - xs).abs()
                        && moved.dist(prev) >= p.min_stitch)
                        .then_some(moved)
                });
                match pts.last().copied() {
                    Some(_) if let Some(moved) = inward => pts.push(moved),
                    // The last row ended too near for a stitch between
                    // (a pass of one row, or rows that meet at a shape's
                    // tip): one needle point turns the corner, whichever
                    // of the two reaches further out, so neither row stops
                    // short of the outline.
                    Some(prev) if prev.dist(start) < p.min_stitch => {
                        let further = if forward {
                            start.x < prev.x
                        } else {
                            start.x > prev.x
                        };
                        if further {
                            *pts.last_mut().unwrap() = start;
                        }
                    }
                    Some(_) => {
                        // Travel from the previous row's end along the
                        // outline. To a row some way off (where a pass
                        // over the rows ends and the next begins), by the
                        // ends of the rows between, `skip` rows a stitch:
                        // straight there could leave the shape.
                        if let Some(from) = last_row {
                            let hops = from.abs_diff(k) / skip.max(1);
                            for h in 1..hops {
                                let m = if k > from {
                                    from + h * skip
                                } else {
                                    from - h * skip
                                };
                                let via = &rows[m];
                                let q = P::new(if forward { via.xa } else { via.xb }, via.y);
                                let prev = *pts.last().unwrap();
                                let d = prev.dist(q);
                                if d > 1e-6 {
                                    let n = (d / p.len).ceil() as usize;
                                    for i in 1..n {
                                        pts.push(prev.lerp(q, i as f64 / n as f64));
                                    }
                                    pts.push(q);
                                }
                            }
                        }
                        let prev = *pts.last().unwrap();
                        // Round a corner the straight way would cut: back
                        // along the row just sewn to where this one is
                        // over it, across, and along this row's line to
                        // its start. All of it on a row or under one.
                        let mut legs = [prev; 4];
                        let mut legs_len = 1usize;
                        if r.dogleg && skip == 1 {
                            let x = prev.x.clamp(r.xa, r.xb);
                            for q in [P::new(x, prev.y), P::new(x, r.y)] {
                                if legs[legs_len - 1].dist(q) > 1e-6 {
                                    legs[legs_len] = q;
                                    legs_len += 1;
                                }
                            }
                        }
                        legs[legs_len] = start;
                        legs_len += 1;
                        for w in legs[..legs_len].windows(2) {
                            let d = w[0].dist(w[1]);
                            let n = (d / p.len).ceil() as usize;
                            for i in 1..n {
                                pts.push(w[0].lerp(w[1], i as f64 / n as f64));
                            }
                            if d > 1e-6 {
                                pts.push(w[1]);
                            }
                        }
                        if pts.last().is_some_and(|l| l.dist(start) > 1e-6) {
                            pts.push(start);
                        }
                    }
                    None => pts.push(start),
                }
                last_row = Some(k);
                let mut push = |q: P| {
                    // Split the (rare) over-long first/last stitch of a row.
                    let prev = *pts.last().unwrap();
                    let n = (prev.dist(q) / p.len).ceil() as usize;
                    for i in 1..n {
                        pts.push(prev.lerp(q, i as f64 / n as f64));
                    }
                    pts.push(q);
                };
                if forward {
                    xs_row.iter().for_each(|&x| push(P::new(x, r.y)));
                } else {
                    xs_row.iter().rev().for_each(|&x| push(P::new(x, r.y)));
                }
                push(P::new(xe, r.y));
            }
            for q in pts.iter_mut() {
                *q = q.rotate(cb, sb) + p.origin;
            }
            pts
        })
        .collect();
    (sewn, toward)
}

/// The bend that takes a line drawn across a shape to a straight one, and
/// back: what a fill whose rows follow the line is made with (see
/// [`guided`]).
///
/// The line is taken as so far to one side (`g`) at each distance along
/// the straight way from its start to its end (`x`), and a point is moved
/// that far back across, and to as far along as the line has run by then
/// (so a stitch as long on the straightened shape as on the bent one).
/// Past its ends the line runs straight on.
struct Bend {
    from: P,
    /// The way from the line's start to its end, and square to it.
    u: P,
    n: P,
    /// How far along the straight way the samples are apart.
    dx: f64,
    /// The line's offset at each sample, and how far it has run by there.
    g: Vec<f64>,
    s: Vec<f64>,
}

/// A drawn line is sampled this far apart along its way, units.
const BEND_STEP: f64 = 10.0;
/// And leans from its way no more than this (rise over run: 60°): its
/// rows lie closer together the more it leans.
pub const BEND_STEEPEST: f64 = 1.73;
/// A shape's outline is cut into pieces no longer than this before it's
/// bent, units: a straight side comes out curved.
const BEND_PIECE: f64 = 5.0;

impl Bend {
    /// `None` for a line with no length from its start to its end.
    fn new(line: &[P]) -> Option<Bend> {
        let (&from, &to) = (line.first()?, line.last()?);
        let way = from.dist(to);
        if !(way.is_finite() && way >= 2.0 * BEND_STEP) {
            return None;
        }
        let u = (to - from).norm();
        let n = u.perp();
        // The line as a height over its way: only where it goes on (a
        // line that doubles back is taken straight across the loop).
        let mut over: Vec<(f64, f64)> = vec![(0.0, 0.0)];
        for &q in &line[1..] {
            let (x, y) = ((q - from).dot(u), (q - from).dot(n));
            if x > over[over.len() - 1].0 + 1e-6 && x <= way {
                over.push((x, y));
            }
        }
        if over[over.len() - 1].0 < way {
            over.push((way, 0.0));
        }
        let m = (way / BEND_STEP).ceil() as usize;
        let dx = way / m as f64;
        let mut g: Vec<f64> = Vec::with_capacity(m + 1);
        let mut i = 0;
        for k in 0..=m {
            let x = k as f64 * dx;
            while i + 2 < over.len() && over[i + 1].0 < x {
                i += 1;
            }
            let ((x0, y0), (x1, y1)) = (over[i], over[i + 1]);
            let t = if x1 > x0 { ((x - x0) / (x1 - x0)).clamp(0.0, 1.0) } else { 0.0 };
            g.push(y0 + t * (y1 - y0));
        }
        // Smoothed (a line drawn by hand, or of a few straight pieces),
        // and no steeper than it may be.
        for _ in 0..2 {
            let was = g.clone();
            for k in 1..m {
                g[k] = (was[k - 1] + 2.0 * was[k] + was[k + 1]) * 0.25;
            }
        }
        let most = BEND_STEEPEST * dx;
        for k in 1..=m {
            g[k] = g[k].clamp(g[k - 1] - most, g[k - 1] + most);
        }
        let mut s = Vec::with_capacity(m + 1);
        s.push(0.0);
        for k in 1..=m {
            s.push(s[k - 1] + dx.hypot(g[k] - g[k - 1]));
        }
        Some(Bend { from, u, n, dx, g, s })
    }

    /// The line's offset and how far it has run, `x` along its way.
    fn at(&self, x: f64) -> (f64, f64) {
        let m = self.g.len() - 1;
        let k = ((x / self.dx).floor().max(0.0) as usize).min(m - 1);
        let t = x / self.dx - k as f64;
        (
            self.g[k] + t * (self.g[k + 1] - self.g[k]),
            self.s[k] + t * (self.s[k + 1] - self.s[k]),
        )
    }

    /// A point of the shape, on the straightened one.
    fn straighten(&self, q: P) -> P {
        let (x, y) = ((q - self.from).dot(self.u), (q - self.from).dot(self.n));
        let (g, s) = self.at(x);
        self.from + self.u * s + self.n * (y - g)
    }

    /// A point of the straightened shape, back on the shape itself.
    fn bend(&self, q: P) -> P {
        let (s, y) = ((q - self.from).dot(self.u), (q - self.from).dot(self.n));
        // How far along its way the line has run `s`.
        let m = self.s.len() - 1;
        let k = self.s.partition_point(|&c| c <= s).clamp(1, m) - 1;
        let run = self.s[k + 1] - self.s[k];
        let x = (k as f64 + (s - self.s[k]) / run) * self.dx;
        self.from + self.u * x + self.n * (y + self.at(x).0)
    }
}

/// Whether `line` is one a [`Bend`] follows as it is: it keeps going on
/// along the way from its start to its end, and nowhere leans from that
/// way by more than a bend allows.
fn leans_gently(line: &[P]) -> bool {
    let (Some(&from), Some(&to)) = (line.first(), line.last()) else {
        return false;
    };
    let way = from.dist(to);
    if way < 2.0 * BEND_STEP {
        return false;
    }
    let u = (to - from).norm();
    line.windows(2).all(|w| {
        let d = w[1] - w[0];
        let (run, rise) = (d.dot(u), d.dot(u.perp()));
        d.len() < 1e-9 || (run > 0.0 && rise.abs() <= BEND_STEEPEST * run)
    })
}

/// A line across a shape as bearings of its own: how far along the line
/// a point is (`s`), and how far to one side of it (`d`). A row of a
/// fill that follows the line keeps one distance from it all the way
/// along: the line itself moved sideways, square to itself (a parallel
/// curve), so the rows are as far apart everywhere and go round whatever
/// the line goes round. What other programs call a guided fill by
/// parallel offset.
///
/// On the inside of a bend the rows shorten, and where one would be
/// further from the line than the middle of the bend they'd cross: a
/// shape that reaches that far isn't followed this way (see
/// [`ALONG_TIGHT`]). Past its ends the line runs straight on.
struct Along {
    /// The line, sampled `h` apart; the way it runs at each sample; and
    /// between each two, how sharply it turns toward its `perp` side
    /// (one over the radius of the turn; below zero, the other way).
    pts: Vec<P>,
    tan: Vec<P>,
    turn: Vec<f64>,
    h: f64,
}

/// The line is sampled this far apart, units.
const ALONG_STEP: f64 = 5.0;
/// A shape reaches no further into a bend of the line than this much of
/// the way to the middle of the bend: its rows there are that much
/// shorter than the line (and on the outside as much longer, their
/// stitches with them), and nearer the middle they'd bunch.
const ALONG_TIGHT: f64 = 0.8;
/// The stitches are made shorter by half of how much longer the outside
/// of the tightest bend makes them: so the longest are a quarter or so
/// over the length set, not most of it again.
const ALONG_SHORTER: f64 = 0.5;
/// And where the inside of a bend draws a row's needle points closer
/// than this much of the length set, some are left out.
const ALONG_CLOSE: f64 = 0.35;
/// A point of an outline is looked for this many samples either side of
/// where the one before it was found.
const ALONG_NEAR: isize = 8;
/// A line too tight for the shape is eased by smoothing it, this many
/// passes at each try: its bends open until the shape fits them (or it's
/// all but straight).
const ALONG_EASE: [usize; 6] = [2, 12, 48, 160, 480, 1440];

/// `line` as `n` pieces of one length.
fn evenly(line: &[P], n: usize) -> Polyline {
    let total = crate::geom::polyline_length(line);
    let step = total / n as f64;
    let mut out = Vec::with_capacity(n + 1);
    let (mut i, mut walked) = (0usize, 0.0);
    for k in 0..=n {
        let at = k as f64 * step;
        while i + 2 < line.len() && walked + line[i].dist(line[i + 1]) < at {
            walked += line[i].dist(line[i + 1]);
            i += 1;
        }
        let seg = line[i].dist(line[i + 1]);
        let t = if seg > 1e-12 { ((at - walked) / seg).clamp(0.0, 1.0) } else { 0.0 };
        out.push(line[i].lerp(line[i + 1], t));
    }
    out
}

impl Along {
    /// `None` for a line too short to follow. `ease`: how many passes
    /// it's smoothed.
    fn new(line: &[P], ease: usize) -> Option<Along> {
        const MAX_ALONG_SAMPLES: usize = 4_000;
        let total = crate::geom::polyline_length(line);
        if line.len() < 2
            || !total.is_finite()
            || total < 4.0 * ALONG_STEP
            || total > MAX_ALONG_SAMPLES as f64 * ALONG_STEP
        {
            return None;
        }
        let mut pts = evenly(line, (total / ALONG_STEP).ceil() as usize);
        let m = pts.len();
        let mut was = pts.clone();
        for _ in 0..ease {
            was.copy_from_slice(&pts);
            for k in 1..m - 1 {
                pts[k] = (was[k - 1] + was[k] * 2.0 + was[k + 1]) * 0.25;
            }
        }
        // (Evenly again: smoothing draws its points together round a bend;
        // a closed or out-and-back guide can collapse during smoothing.)
        let total = crate::geom::polyline_length(&pts);
        if !total.is_finite() || total < 4.0 * ALONG_STEP {
            return None;
        }
        let n = ((total / ALONG_STEP).ceil() as usize).clamp(2, MAX_ALONG_SAMPLES);
        let pts = evenly(&pts, n);
        let h = total / n as f64;
        if !(h.is_finite() && h > 1e-6) {
            return None;
        }
        let tan: Vec<P> = (0..=n)
            .map(|k| (pts[(k + 1).min(n)] - pts[k.saturating_sub(1)]).norm())
            .collect();
        let turn = (0..n)
            .map(|k| (tan[k + 1] - tan[k]).dot((tan[k] + tan[k + 1]).norm().perp()) / h)
            .collect();
        Some(Along { pts, tan, turn, h })
    }

    fn len(&self) -> f64 {
        (self.pts.len() - 1) as f64 * self.h
    }

    /// The line's point `s` along it, and the way it runs there.
    fn frame(&self, s: f64) -> (P, P) {
        let n = self.pts.len() - 1;
        if s <= 0.0 {
            return (self.pts[0] + self.tan[0] * s, self.tan[0]);
        }
        if s >= self.len() {
            return (self.pts[n] + self.tan[n] * (s - self.len()), self.tan[n]);
        }
        let k = ((s / self.h).floor() as usize).min(n - 1);
        let t = s / self.h - k as f64;
        (
            self.pts[k].lerp(self.pts[k + 1], t),
            self.tan[k].lerp(self.tan[k + 1], t).norm(),
        )
    }

    /// How sharply it turns `s` along it.
    fn turn_at(&self, s: f64) -> f64 {
        if s <= 0.0 || s >= self.len() {
            return 0.0;
        }
        self.turn[((s / self.h).floor() as usize).min(self.turn.len() - 1)]
    }

    /// A point given by the line (`s` along it, `d` to its side), where
    /// it is on the shape.
    fn back(&self, q: P) -> P {
        let (o, t) = self.frame(q.x);
        o + t.perp() * q.y
    }

    /// A point of the shape as the line gives it: (`s`, `d`). `near`: how
    /// far along the point before it was found (the next one of an
    /// outline is looked for close by: the nearest of the whole line may
    /// be another stretch of it altogether).
    fn by(&self, q: P, near: Option<f64>) -> P {
        let n = (self.pts.len() - 1) as isize;
        // (Piece -1 is the run before its start, piece n the run past
        // its end.)
        let (lo, hi) = match near {
            Some(s) => {
                let k = (s / self.h).floor() as isize;
                ((k - ALONG_NEAR).max(-1), (k + ALONG_NEAR).min(n))
            }
            None => (-1, n),
        };
        let mut best = (f64::MAX, 0.0);
        for k in lo..=hi {
            let (s, at) = if k < 0 {
                let t = (q - self.pts[0]).dot(self.tan[0]).min(0.0);
                (t, self.pts[0] + self.tan[0] * t)
            } else if k >= n {
                let last = self.pts[n as usize];
                let t = (q - last).dot(self.tan[n as usize]).max(0.0);
                (self.len() + t, last + self.tan[n as usize] * t)
            } else {
                let (a, b) = (self.pts[k as usize], self.pts[k as usize + 1]);
                let ab = b - a;
                let t = ((q - a).dot(ab) / ab.dot(ab).max(1e-12)).clamp(0.0, 1.0);
                ((k as f64 + t) * self.h, a + ab * t)
            };
            let far = q.dist(at);
            if far < best.0 {
                best = (far, s);
            }
        }
        // Then square to the line as `frame` has it (the way it runs is
        // eased from sample to sample, not turned at each).
        let mut s = best.1;
        for _ in 0..6 {
            let (o, t) = self.frame(s);
            let d = (q - o).dot(t.perp());
            s += (q - o).dot(t) / (1.0 - self.turn_at(s) * d).max(0.25);
        }
        let (o, t) = self.frame(s);
        P::new(s, (q - o).dot(t.perp()))
    }

    /// The shape's outlines as the line gives them, cut into short
    /// pieces first (a straight side comes out curved). `None` for a
    /// shape that reaches too far into one of the line's bends, or whose
    /// outline can't be followed along the line all the way round.
    fn straightened(&self, rings: &[Polyline]) -> Option<Vec<Polyline>> {
        let mut out = Vec::with_capacity(rings.len());
        for ring in rings {
            let n = ring.len();
            let mut flat: Polyline = Vec::with_capacity(n * 2);
            let mut near = None;
            // From one point of the outline to the next: no further along
            // the line than a piece of outline can be (it's skipped over
            // a stretch of the line otherwise), and at neither end deeper
            // into any bend of the line between them than rows can go.
            let fits = |from: Option<P>, q: P| -> bool {
                let from = from.unwrap_or(q);
                if (q.x - from.x).abs() > BEND_PIECE / (1.0 - ALONG_TIGHT) + 1.0 {
                    return false;
                }
                let (lo, hi) = (from.x.min(q.x), from.x.max(q.x));
                let steps = ((hi - lo) / self.h).ceil() as usize;
                (0..=steps).all(|k| {
                    let turn = self.turn_at(lo + (hi - lo) * k as f64 / steps.max(1) as f64);
                    turn * from.y <= ALONG_TIGHT && turn * q.y <= ALONG_TIGHT
                })
            };
            for i in 0..n {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                let pieces = (a.dist(b) / BEND_PIECE).ceil().max(1.0) as usize;
                for j in 0..pieces {
                    let q = self.by(a.lerp(b, j as f64 / pieces as f64), near);
                    if !fits(flat.last().copied(), q) {
                        return None;
                    }
                    near = Some(q.x);
                    flat.push(q);
                }
            }
            // (Round it and back to where it began.)
            if let (Some(&first), Some(&start)) = (ring.first(), flat.first())
                && self.by(first, near).dist(start) > 1.0
            {
                return None;
            }
            out.push(flat);
        }
        Some(out)
    }
}

/// How far (units) a side of a shape may wander from where it mostly
/// lies, measured across the line it's filled along, and still have the
/// rows beside it run exactly along it: see [`Level`].
const LEVEL_REACH: f64 = 5.0;
/// And no further than this much of how wide the shape is (a narrow
/// shape's rows aren't drawn together to meet its sides).
const LEVEL_OF_WIDTH: f64 = 0.15;
/// How steeply (across the line, for each unit along it) a side may run
/// and still be one the rows run beside. Steeper is an end of the shape,
/// cut across the line, or a step in its side: rows end against it.
const LEVEL_SLOPE: f64 = 0.5;

/// A shape taken to where its line is straight (see [`Along`]) has two
/// long sides, each nearly level where the shape is as wide all the way
/// along: a stroke's. Nearly: the line is its middle only as closely as
/// that was found, so a side wavers by a fraction of a millimetre across
/// the rows that run beside it, and each time it crosses one, that row
/// is cut in two. The outermost rows come out as slivers, each a piece
/// of thread of its own to get to and from.
///
/// So the rows beside such a side run exactly along it. The shape is
/// shifted, across the line only and by no more than [`LEVEL_REACH`], to
/// where each side is level wherever it's that close to where it mostly
/// lies; it's filled there, and the stitches are shifted back. The
/// outline comes back to itself, so what's covered is the shape's own to
/// the last stitch; the rows between the sides are a hair nearer or
/// further apart where the shape is a hair narrower or wider.
///
/// The shift is of everything between two lines, one along each side, to
/// where those lines are level: a line is its side where the side is
/// close to level, and carries on from there past where it isn't (an end
/// of the shape cut across the line, a side drawing in to a tip), so the
/// rows that end against those run straight up to them. A side that goes
/// its own way for most of its length (a leaf's, or a block's under a
/// line that crosses it at a slant) has no such line, and is left as it
/// is.
struct Level {
    /// The line along each side: how far along (rising), and how far
    /// across. Empty for a side that isn't level: its line is where it
    /// mostly lies, and nothing is shifted to it.
    low: Vec<P>,
    high: Vec<P>,
    /// Where each side mostly lies: where its line is taken to.
    low_at: f64,
    high_at: f64,
}

impl Level {
    /// For a shape with one outline that the line crosses the whole
    /// length of: any other is filled as it is.
    fn new(rings: &[Polyline]) -> Option<Level> {
        let [ring] = rings else { return None };
        let n = ring.len();
        if n < 8 {
            return None;
        }
        let by_x = |a: &usize, b: &usize| ring[*a].x.total_cmp(&ring[*b].x);
        let (first, last) = ((0..n).min_by(by_x)?, (0..n).max_by(by_x)?);
        let length = ring[last].x - ring[first].x;
        if length < 4.0 * ALONG_STEP {
            return None;
        }
        // One side each way round from its first end to its last, going
        // on along the line all the way (but for the waver of an end cut
        // square across it).
        let side = |step: usize| -> Option<Vec<P>> {
            let mut out = vec![ring[first]];
            let mut k = first;
            while k != last {
                k = (k + step) % n;
                let mut q = ring[k];
                let was = out[out.len() - 1].x;
                if q.x < was - 1.0 {
                    return None;
                }
                q.x = q.x.max(was);
                out.push(q);
            }
            Some(out)
        };
        let (a, b) = (side(1)?, side(n - 1)?);
        let mid = ring[first].x + length / 2.0;
        let (low, high) = if Level::on(&a, mid) <= Level::on(&b, mid) { (a, b) } else { (b, a) };
        // Where each mostly lies: half its length is to either side of it.
        let steps = (length / ALONG_STEP).ceil() as usize;
        let most = |side: &[P]| {
            let mut ys: Vec<f64> = (0..=steps)
                .map(|k| Level::on(side, ring[first].x + length * k as f64 / steps as f64))
                .collect();
            ys.sort_by(f64::total_cmp);
            ys[ys.len() / 2]
        };
        let (low_at, high_at) = (most(&low), most(&high));
        if high_at - low_at <= 2.0 * LEVEL_REACH {
            return None;
        }
        let reach = LEVEL_REACH.min(LEVEL_OF_WIDTH * (high_at - low_at));
        // A side's line: through each point of it that's within reach of
        // where it mostly lies, on a stretch that runs along the rows.
        // Half its length or more, or it's no level side.
        let line = |side: &[P], at: f64| -> Vec<P> {
            let gentle = |a: P, b: P| b.x - a.x > 1e-9 && (b.y - a.y).abs() <= LEVEL_SLOPE * (b.x - a.x);
            let on: Vec<bool> = (0..side.len())
                .map(|k| {
                    (side[k].y - at).abs() <= reach
                        && ((k > 0 && gentle(side[k - 1], side[k]))
                            || (k + 1 < side.len() && gentle(side[k], side[k + 1])))
                })
                .collect();
            let level: f64 = (1..side.len())
                .filter(|&k| on[k - 1] && on[k])
                .map(|k| side[k].x - side[k - 1].x)
                .sum();
            if 2.0 * level < length {
                return Vec::new();
            }
            (0..side.len()).filter(|&k| on[k]).map(|k| side[k]).collect()
        };
        let level = Level { low: line(&low, low_at), high: line(&high, high_at), low_at, high_at };
        // (One that's level already, a block's under a straight line, is
        // a plain fill's to the last digit: left be.)
        let moved = |line: &[P], at: f64| line.iter().any(|q| (q.y - at).abs() > 1e-6);
        (moved(&level.low, low_at) || moved(&level.high, high_at)).then_some(level)
    }

    /// How far across a side (or its line) is, `x` along: as far as at
    /// its end, beyond that.
    fn on(side: &[P], x: f64) -> f64 {
        let k = side.partition_point(|q| q.x < x).clamp(1, side.len() - 1);
        let (a, b) = (side[k - 1], side[k]);
        if b.x - a.x < 1e-12 || x >= b.x {
            b.y
        } else if x <= a.x {
            a.y
        } else {
            a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x)
        }
    }

    /// The two sides' lines, `x` along.
    fn at(&self, x: f64) -> (f64, f64) {
        let of = |line: &[P], at: f64| match line.len() {
            0 => at,
            1 => line[0].y,
            _ => Level::on(line, x),
        };
        (of(&self.low, self.low_at), of(&self.high, self.high_at))
    }

    /// A point of the shape, where it's filled. (The lines are never
    /// nearer than the shape is wide less twice the reach: more than
    /// nothing.)
    fn to(&self, q: P) -> P {
        let (lo, hi) = self.at(q.x);
        P::new(q.x, self.low_at + (q.y - lo) / (hi - lo) * (self.high_at - self.low_at))
    }

    /// And a stitch of the fill, back in the shape.
    fn back(&self, q: P) -> P {
        let (lo, hi) = self.at(q.x);
        P::new(q.x, lo + (q.y - self.low_at) / (self.high_at - self.low_at) * (hi - lo))
    }
}

/// Whether a fill of `rings` whose rows follow `line` has each row a
/// parallel of the line as it's laid (see [`guided`]): not of the line
/// eased flatter, nor the line moved across the shape (which a line
/// leaning no more than [`BEND_STEEPEST`] is, where this isn't so).
pub fn parallel_rows(rings: &[Polyline], line: &[P]) -> bool {
    Along::new(line, ALONG_EASE[0])
        .and_then(|by| {
            let straight = by.straightened(rings)?;
            // (Its stitches no longer on the outside of its tightest
            // bend, shortened as they are for it, than `guided_at` keeps
            // them.)
            let longer = straight
                .iter()
                .flatten()
                .map(|q| -by.turn_at(q.x) * q.y)
                .fold(0.0, f64::max);
            let most = (1.0 + longer) / (1.0 + ALONG_SHORTER * longer.min(ALONG_TIGHT));
            (most <= (1.0 + ALONG_TIGHT) * 1.02).then_some(())
        })
        .is_some()
}

/// [`tatami`] with rows that follow `line`, laid across the shape,
/// instead of running straight at `p.angle` (which is left out: they run
/// the way the line goes). What other programs call a guided fill, or a
/// fill with a curved stitch angle.
///
/// The shape is taken to where the line is straight, filled there as any
/// shape is, and the stitches taken back: so its sections, its rows'
/// ends, and the needle points staggered from row to row are a plain
/// fill's. One of two ways, as other programs' guided fills have them:
///
/// - Each row a parallel of the line, one distance from it all the way
///   (see [`Along`]): rows as far apart everywhere, round any bend. For
///   a shape that lies within the line's bends: a shape following its own
///   middle line does.
/// - Each row the line itself, moved across the shape (see [`Bend`]): for
///   a line that waves across a shape wider than its bends are. Where
///   the line leans from its own way the rows lie closer together.
///
/// A shape too wide for the first, under a line that turns too far for
/// the second, follows the line eased until its bends are open enough.
/// A line too short to follow is a plain fill the way it points.
pub fn guided(rings: &[Polyline], rule: FillRule, p: &FillParams, line: &[P]) -> Vec<Polyline> {
    guided_at(rings, rule, p, line, 0.0)
}

/// The shape taken to where `line` is straight, as [`guided`] takes it,
/// for rows laid there to follow the line: the shape there, the angle
/// rows there run at, and the way back from there. None where the line
/// is too short to follow.
pub fn straightened_by(rings: &[Polyline], line: &[P]) -> Option<(Vec<Polyline>, f64, Box<dyn Fn(P) -> P>)> {
    let along = |ease: usize| -> Option<(Vec<Polyline>, f64, Box<dyn Fn(P) -> P>)> {
        let by = Along::new(line, ease)?;
        let straight = by.straightened(rings)?;
        Some((straight, 0.0, Box::new(move |q| by.back(q))))
    };
    if let Some(it) = along(ALONG_EASE[0]) {
        return Some(it);
    }
    if leans_gently(line)
        && let Some(bend) = Bend::new(line)
    {
        let straight: Vec<Polyline> = rings
            .iter()
            .map(|ring| {
                let n = ring.len();
                let mut out = Vec::with_capacity(n * 2);
                for i in 0..n {
                    let (a, b) = (ring[i], ring[(i + 1) % n]);
                    let pieces = (a.dist(b) / BEND_PIECE).ceil().max(1.0) as usize;
                    out.extend((0..pieces).map(|j| bend.straighten(a.lerp(b, j as f64 / pieces as f64))));
                }
                out
            })
            .collect();
        let angle = bend.u.y.atan2(bend.u.x);
        return Some((straight, angle, Box::new(move |q| bend.bend(q))));
    }
    ALONG_EASE[1..].iter().find_map(|&ease| along(ease))
}

/// [`guided`] with rows that cross the line at `across` (radians) all
/// the way along it, instead of following it: square to it, the rows
/// that lie under a fill that follows it (they cross its stitches
/// wherever it has turned to).
pub fn guided_at(
    rings: &[Polyline],
    rule: FillRule,
    p: &FillParams,
    line: &[P],
    across: f64,
) -> Vec<Polyline> {
    let along = |a: P, b: P| (b.y - a.y).atan2(b.x - a.x);
    let follows = across == 0.0;
    let plain = || {
        let angle = match (line.first(), line.last()) {
            (Some(&a), Some(&b)) if a.dist(b) > 1e-6 => along(a, b) + across,
            _ => p.angle + across,
        };
        tatami(rings, rule, &FillParams { angle, ..p.clone() })
    };
    let parallel = |ease: usize| -> Option<Vec<Polyline>> {
        let by = Along::new(line, ease)?;
        let straight = by.straightened(rings)?;
        // How much longer the outside of its tightest bend makes a stitch.
        let longer = straight
            .iter()
            .flatten()
            .map(|q| -by.turn_at(q.x) * q.y)
            .fold(0.0, f64::max);
        // On the outside of a curve, the same distance along the flat
        // row covers more cloth. Keep the tips within the reserved band.
        let mut texture = p.texture;
        if follows && longer > 1e-6 {
            texture.feather_mm /= 1.0 + longer;
        }
        let longer = longer.min(ALONG_TIGHT);
        // (A straight line's stitches are the length set, to the last
        // digit: a plain fill's needle points. So are those of rows that
        // cross the line: a bend draws them together, not out.)
        let longer = if longer < 1e-6 || !follows { 0.0 } else { longer };
        let flat = FillParams {
            angle: across,
            origin: by.by(p.origin, None),
            len: p.len / (1.0 + ALONG_SHORTER * longer),
            texture,
            ..p.clone()
        };
        let close = ALONG_CLOSE * p.len;
        // (Rows that follow the line run exactly along a side that's
        // all but level: see `Level`.)
        let level = if follows { Level::new(&straight) } else { None };
        let sections = match &level {
            Some(level) => {
                let levelled: Vec<Polyline> = straight
                    .iter()
                    .map(|ring| ring.iter().map(|&q| level.to(q)).collect())
                    .collect();
                tatami(&levelled, rule, &flat)
                    .into_iter()
                    .map(|section| section.into_iter().map(|q| level.back(q)).collect())
                    .collect()
            }
            None => tatami(&straight, rule, &flat),
        };
        let rows: Vec<Polyline> = sections
            .into_iter()
            .map(|section: Polyline| {
                // A needle point along a row (not where it turns at its
                // end) that the inside of a bend has brought too close to
                // the one before is left out.
                let mut kept: Polyline = Vec::with_capacity(section.len());
                for (k, &flat) in section.iter().enumerate() {
                    let q = by.back(flat);
                    let drawn_in = follows && by.turn_at(flat.x) * flat.y > 0.25;
                    if drawn_in
                        && let (Some(&a), Some(&next)) = (kept.last(), section.get(k + 1))
                        && a.dist(q) < close
                        && (q - a).norm().dot((by.back(next) - q).norm()) > 0.9
                    {
                        continue;
                    }
                    kept.push(q);
                }
                kept
            })
            .collect();
        // (No stitch longer than the outside of the tightest bend makes
        // one: or the shape wasn't taken there and back as one piece.)
        let most = p.len.max(p.spacing) * (1.0 + ALONG_TIGHT) * 1.02 + 1.0;
        rows.iter()
            .flat_map(|r| r.windows(2))
            .all(|w| w[0].dist(w[1]) <= most)
            .then_some(rows)
    };
    if let Some(rows) = parallel(ALONG_EASE[0]) {
        return rows;
    }
    if leans_gently(line)
        && let Some(bend) = Bend::new(line)
    {
        let straight: Vec<Polyline> = rings
            .iter()
            .map(|ring| {
                let n = ring.len();
                let mut out = Vec::with_capacity(n * 2);
                for i in 0..n {
                    let (a, b) = (ring[i], ring[(i + 1) % n]);
                    let pieces = (a.dist(b) / BEND_PIECE).ceil().max(1.0) as usize;
                    out.extend((0..pieces).map(|j| bend.straighten(a.lerp(b, j as f64 / pieces as f64))));
                }
                out
            })
            .collect();
        let flat = FillParams {
            angle: bend.u.y.atan2(bend.u.x) + across,
            origin: bend.straighten(p.origin),
            ..p.clone()
        };
        return tatami(&straight, rule, &flat)
            .into_iter()
            .map(|section| section.into_iter().map(|q| bend.bend(q)).collect())
            .collect();
    }
    ALONG_EASE[1..].iter().find_map(|&ease| parallel(ease)).unwrap_or_else(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f64, y0: f64, w: f64) -> Polyline {
        vec![
            P::new(x0, y0),
            P::new(x0 + w, y0),
            P::new(x0 + w, y0 + w),
            P::new(x0, y0 + w),
        ]
    }

    /// Sewn toward an exit partway down a C, its rows are sewn in two
    /// halves that both end beside it, every needle point is where it'd be
    /// anyway, and any more are on a row (where a turn falls on the other
    /// side now, round the corner along the row just sewn: see `dogleg`).
    #[test]
    fn sewn_toward_an_exit_the_same_rows_end_beside_it() {
        let cee = vec![
            P::new(0.0, 0.0),
            P::new(300.0, 0.0),
            P::new(300.0, 80.0),
            P::new(80.0, 80.0),
            P::new(80.0, 220.0),
            P::new(300.0, 220.0),
            P::new(300.0, 300.0),
            P::new(0.0, 300.0),
        ];
        let p = params();
        let plain = tatami(std::slice::from_ref(&cee), FillRule::NonZero, &p);
        let points = |secs: &[Polyline]| {
            let mut v: Vec<(i64, i64)> = secs
                .iter()
                .flatten()
                .map(|q| ((q.x * 100.0).round() as i64, (q.y * 100.0).round() as i64))
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        for exit in [P::new(300.0, 40.0), P::new(0.0, 150.0), P::new(150.0, 300.0)] {
            let (secs, toward) =
                tatami_toward(std::slice::from_ref(&cee), FillRule::NonZero, &p, exit);
            let halves = usize::from(exit.y == 40.0 || exit.y == 150.0);
            assert_eq!(toward, 1 + halves, "{exit:?}");
            assert_eq!(secs.len(), plain.len() + halves, "{exit:?}");
            let (now, was) = (points(&secs), points(&plain));
            assert!(was.iter().all(|q| now.binary_search(q).is_ok()), "{exit:?}");
            let rows: Vec<i64> = was.iter().map(|q| q.1).collect();
            assert!(now.iter().all(|q| rows.contains(&q.1)), "{exit:?}: off the rows");
            // (At the end of a row: on an edge the rows run along, the row
            // beside it.)
            for s in &secs[secs.len() - toward..] {
                let end = *s.last().unwrap();
                let near = if exit.y == 300.0 { (end.y - exit.y).abs() } else { end.dist(exit) };
                assert!(near < 5.0, "{exit:?}: a section ends at {end:?}");
            }
        }
    }

    /// A line drawn out and back to where it began smooths away to
    /// nothing: the fill is sewn plain, not left without stitches. (Nor is
    /// a line with a point that isn't a number followed.)
    #[test]
    fn a_line_folded_back_on_itself_leaves_a_plain_fill() {
        assert!(Bend::new(&[P::new(f64::NAN, 0.0), P::new(10.0, 0.0)]).is_none());
        let ring = square(0.0, 0.0, 100.0);
        let fold = vec![P::new(0.0, 0.0), P::new(30.0, 0.0), P::new(0.0, 0.0)];
        let plain = tatami(std::slice::from_ref(&ring), FillRule::NonZero, &params());
        let rows = guided(std::slice::from_ref(&ring), FillRule::NonZero, &params(), &fold);
        assert!(!plain.is_empty());
        assert_eq!(rows, plain);
    }

    fn params() -> FillParams {
        FillParams {
            angle: 0.0,
            spacing: 2.5,
            len: 30.0,
            inset: 0.0,
            pull: 0.0,
            texture: Texture::default(),
            bottom_up: false,
            min_stitch: 0.0,
            origin: P::default(),
            pattern: None,
            pattern_only: None,
            fade: 0.0,
        }
    }

    #[test]
    fn texture_keeps_the_old_grid_and_varies_points_within_length_limits() {
        let standard = Texture::default();
        assert_eq!(standard.needles(-1, 5.0, 100.0, 30.0, 0.0), [22.5, 52.5, 82.5]);
        let half = Texture { stagger: 2, ..standard };
        assert_eq!(half.needles(1, 5.0, 100.0, 30.0, 0.0), [15.0, 45.0, 75.0]);
        let t = Texture { randomness: 100.0, ..standard };
        for k in -60..60 {
            let points = t.needles(k, -210.0, 300.0, 30.0, 18.0);
            assert_eq!(points, t.needles(k, -210.0, 300.0, 30.0, 18.0));
            assert_ne!(points, t.needles(k + 4, -210.0, 300.0, 30.0, 18.0));
            assert!(points.windows(2).all(|w| (18.0..=30.0).contains(&(w[1] - w[0]))));
        }
    }

    #[test]
    fn feathered_ends_follow_the_angle_not_the_sewing_order() {
        let ring = square(0.0, 0.0, 100.0);
        for side in [FeatherSide::Start, FeatherSide::End, FeatherSide::Both] {
            let texture = Texture { side, feather_mm: 2.0, ..Texture::FUR };
            let p = FillParams { texture, spacing: 4.0, min_stitch: 3.0, ..params() };
            let sew = |p| tatami(std::slice::from_ref(&ring), FillRule::NonZero, &p);
            let rows = sew(p.clone());
            assert_eq!(rows, sew(p.clone()));
            assert_eq!(rows.len(), 1);
            let reverse = sew(FillParams { bottom_up: true, ..p.clone() });
            let span = |lines: &[Polyline], y| {
                lines.iter().flatten().filter(|q| q.y == y)
                    .fold((100.0_f64, 0.0_f64), |(l, r), q| (l.min(q.x), r.max(q.x)))
            };
            for k in 0..25 {
                let y = k as f64 * 4.0 + 2.0;
                let (l, r) = span(&rows, y);
                assert_eq!((l, r), span(&reverse, y));
                assert!((0.0..=20.0).contains(&l) && (80.0..=100.0).contains(&r));
                assert_eq!(l == 0.0, side == FeatherSide::End);
                assert_eq!(r == 100.0, side == FeatherSide::Start);
            }
            assert!(rows[0].windows(2).all(|w| (3.0..=30.00001).contains(&w[0].dist(w[1]))));
            let mut moved = ring.clone();
            let delta = P::new(20.0, 12.0);
            for q in &mut moved { *q = *q + delta; }
            let shifted = tatami(&[moved], FillRule::NonZero, &FillParams { origin: delta, ..p });
            assert_eq!(shifted[0], rows[0].iter().map(|&q| q + delta).collect::<Polyline>());
        }
    }

    #[test]
    fn outside_feather_extends_only_the_selected_ends_and_keeps_gaps_open() {
        let rings = [square(0.0, 0.0, 100.0), square(112.0, 0.0, 100.0)];
        for side in [FeatherSide::Start, FeatherSide::End, FeatherSide::Both] {
            let texture = Texture {
                position: FeatherPosition::Outside, side, feather_mm: 5.0, ..Texture::FUR
            };
            let p = FillParams { texture, pull: 2.0, spacing: 4.0, min_stitch: 3.0, ..params() };
            let rows = tatami(&rings, FillRule::NonZero, &p);
            assert_eq!(rows.len(), 2);
            assert!(rows[0].iter().all(|q| q.x <= 104.5));
            assert!(rows[1].iter().all(|q| q.x >= 107.5));
            for k in 0..25 {
                let y = k as f64 * p.spacing + p.spacing / 2.0;
                let xs = rows.iter().flatten().filter(|q| q.y == y).map(|q| q.x);
                let left = xs.clone().reduce(f64::min).unwrap();
                let right = xs.reduce(f64::max).unwrap();
                assert!((-52.0..=-2.0).contains(&left) && (214.0..=264.0).contains(&right));
                assert_eq!(left == -2.0, side == FeatherSide::End);
                assert_eq!(right == 214.0, side == FeatherSide::Start);
            }
            assert!(rows.iter().flat_map(|r| r.windows(2))
                .all(|w| (3.0..=30.00001).contains(&w[0].dist(w[1]))));
        }
    }

    #[test]
    fn texture_respects_slivers_holes_and_guides() {
        let t = Texture { feather_mm: Texture::MAX_DEPTH, ..Texture::FUR };
        for k in 0..100 {
            let (a, b) = t.ends(k, 0.0, 6.0, 4.0);
            assert!(a >= 0.0 && b <= 6.0 && b - a >= 4.0 - 1e-8);
        }
        let rings = vec![square(0.0, 0.0, 300.0), square(100.0, 100.0, 100.0)];
        let (core, rule) = t.core(&rings, FillRule::EvenOdd, 0.0, false);
        let inside = |x, y| crate::geom::point_inside(&core, rule, P::new(x, y));
        assert!(inside(150.0, 30.0));
        assert!(!inside(30.0, 30.0) && !inside(270.0, 30.0));
        assert!(!inside(90.0, 150.0) && !inside(210.0, 150.0));
        let p = FillParams { texture: t, ..params() };
        let path = [P::new(0.0, 100.0), P::new(150.0, 120.0), P::new(300.0, 100.0)];
        let sew = |p| guided(&rings, FillRule::EvenOdd, p, &path);
        let rows = sew(&p);
        assert!(!rows.is_empty());
        assert_eq!(rows, sew(&p));
        assert_ne!(rows, sew(&params()));
        assert!(rows.iter().flatten().all(|q| q.x.is_finite() && q.y.is_finite()));
    }

    #[test]
    fn a_fill_that_fades_opens_its_rows_up_across_the_shape() {
        // A 20 mm square, rows 0.4 mm apart. Each row's place: where its
        // long stitches lie.
        let rows = |fade: f64| -> Vec<f64> {
            let p = FillParams {
                spacing: 4.0,
                fade,
                ..params()
            };
            let sections = tatami(&[square(0.0, 0.0, 200.0)], FillRule::NonZero, &p);
            assert_eq!(sections.len(), 1, "one piece of thread");
            let mut ys: Vec<f64> = sections[0].iter().map(|q| q.y).collect();
            ys.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            ys
        };
        let plain = rows(0.0);
        assert_eq!(plain.len(), 50);
        let faded = rows(1.0);
        // Half the stitching, all told: whole at one side, none at the other.
        assert!((faded.len() as i64 - 25).abs() <= 1, "{}", faded.len());
        let gaps: Vec<f64> = faded.windows(2).map(|w| w[1] - w[0]).collect();
        assert!((gaps[0] - 4.0).abs() < 0.2, "{}", gaps[0]);
        assert!(gaps.windows(2).all(|w| w[1] >= w[0] - 1e-6), "{gaps:?}");
        assert!(*gaps.last().unwrap() > 12.0, "{gaps:?}");
        // Bare cloth at the far side.
        assert!(*faded.last().unwrap() < 185.0);
        // The other way: the same rows, from the far side.
        let back = rows(-1.0);
        assert_eq!(back.len(), faded.len());
        for (a, b) in back.iter().rev().zip(&faded) {
            assert!((200.0 - a - b).abs() < 0.5, "{a} {b}");
        }
        // Half faded: the far side still sewn, at twice the spacing.
        let half = rows(0.5);
        let last = half[half.len() - 1] - half[half.len() - 2];
        assert!((last - 8.0).abs() < 0.5, "{last}");
    }

    #[test]
    fn a_fill_laid_out_from_its_origin_moves_with_it() {
        // An L, awkward enough to come out in more than one section.
        let ring = |d: P| -> Polyline {
            [
                (0.0, 0.0),
                (100.0, 0.0),
                (100.0, 37.0),
                (41.0, 37.0),
                (41.0, 113.0),
                (0.0, 113.0),
            ]
            .iter()
            .map(|&(x, y)| P::new(x, y) + d)
            .collect()
        };
        let at = |d: P, origin: P| {
            let p = FillParams {
                angle: 0.4,
                origin,
                ..params()
            };
            tatami(&[ring(d)], FillRule::NonZero, &p)
        };
        let here = at(P::default(), P::default());
        for d in [P::new(1.3, 0.0), P::new(0.0, 1.1), P::new(-37.7, 212.9)] {
            // Moved with its origin: the same stitches, moved.
            let there = at(d, d);
            assert_eq!(there.len(), here.len());
            for (a, b) in there.iter().zip(&here) {
                assert_eq!(a.len(), b.len());
                assert!(a.iter().zip(b).all(|(p, q)| (*p - d).dist(*q) < 1e-6));
            }
        }
        // Moved under an origin that stays put, the rows fall elsewhere.
        let slid = at(P::new(0.0, 1.1), P::default());
        let same = slid.len() == here.len()
            && slid.iter().zip(&here).all(|(a, b)| {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(p, q)| (*p - P::new(0.0, 1.1)).dist(*q) < 1e-6)
            });
        assert!(!same);
    }

    #[test]
    fn a_stem_under_a_crossbar_is_one_section_joined_along_the_rows() {
        // A T: the crossbar's rows, then the stem's. A stitch from the
        // end of the last crossbar row to the stem would cut the corner
        // outside the shape, so the stem used to be a section of its own
        // (and a row or two split off like that at a wavy edge was sewn
        // after the rest, the thread taken to it across the fill). Now
        // it's the same section: back along the crossbar's last row to
        // over the stem, and on.
        let t = [vec![
            P::new(0.0, 0.0),
            P::new(300.0, 0.0),
            P::new(300.0, 50.0),
            P::new(180.0, 50.0),
            P::new(180.0, 200.0),
            P::new(120.0, 200.0),
            P::new(120.0, 50.0),
            P::new(0.0, 50.0),
        ]];
        let sections = tatami(&t, FillRule::NonZero, &params());
        assert_eq!(sections.len(), 1);
        let pts = &sections[0];
        // Every stitch stays in the T: no corner cut across the open
        // cloth beside the stem.
        for w in pts.windows(2) {
            for k in 0..=4 {
                let q = w[0].lerp(w[1], k as f64 / 4.0);
                let inside = if q.y <= 50.0 {
                    q.x > -0.01 && q.x < 300.01
                } else {
                    q.x > 119.99 && q.x < 180.01
                };
                assert!(inside && q.y > -0.01 && q.y < 200.01, "{q:?}");
            }
        }
        // And all of it is sewn: rows the crossbar's width, rows the
        // stem's, down to its foot.
        assert!(pts.iter().any(|q| q.x < 1.0) && pts.iter().any(|q| q.x > 299.0));
        assert!(pts.iter().any(|q| q.y > 195.0));
        // In passes (a shortest stitch over twice as long as the rows are
        // apart) the turns skip rows, and the two stay separate, as before.
        let passes = FillParams {
            min_stitch: 6.0,
            ..params()
        };
        assert_eq!(tatami(&t, FillRule::NonZero, &passes).len(), 2);
    }

    #[test]
    fn rows_closer_than_the_shortest_stitch_are_sewn_in_passes() {
        let sq = [square(0.0, 0.0, 100.0)];
        let usual = tatami(&sq, FillRule::NonZero, &params()).remove(0);
        // The same needle points, whatever the order (and however often:
        // the way from one pass to the next goes by row ends it has sewn).
        let key = |q: &P| ((q.x * 1e3).round() as i64, (q.y * 1e3).round() as i64);
        let sorted = |pts: &[P]| {
            let mut k: Vec<_> = pts.iter().map(key).collect();
            k.sort();
            k.dedup();
            k
        };
        // 0.6 mm over 0.25 mm rows, and 0.4 mm over 0.15 mm rows: three
        // passes. (Over twice as far as the rows are apart: closer, they're
        // sewn row after row; below.)
        for (spacing, min, passes) in [(2.5, 6.0, 3.0), (1.5, 4.0, 3.0)] {
            let mut p = params();
            p.spacing = spacing;
            let plain = tatami(&sq, FillRule::NonZero, &p).remove(0);
            p.min_stitch = min;
            let s = tatami(&sq, FillRule::NonZero, &p).remove(0);
            let shortest = s
                .windows(2)
                .map(|w| w[0].dist(w[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(shortest >= min - 1e-9, "{spacing}: a {shortest} stitch");
            assert_eq!(
                sorted(&s),
                sorted(&plain),
                "{spacing}: the same needle points"
            );
            // Each turn is a stitch up the edge, `passes` rows long.
            let turns: Vec<f64> = s
                .windows(2)
                .filter(|w| (w[0].x - w[1].x).abs() < 1e-6)
                .map(|w| (w[0].y - w[1].y).abs())
                .collect();
            assert!(turns.len() > 30);
            assert!(
                turns.iter().all(|t| *t >= spacing * passes - 1e-6),
                "{spacing}"
            );
            assert!(s.windows(2).all(|w| w[0].dist(w[1]) <= 30.0 + 1e-6));
        }
        // Rows no closer than the shortest stitch are sewn as ever.
        let mut p = params();
        p.min_stitch = 2.5;
        assert_eq!(tatami(&sq, FillRule::NonZero, &p).remove(0), usual);
        // Closer, but at least half of it apart (0.3 mm over 0.25 mm rows:
        // the usual shortest stitch over the usual rows): row after row,
        // each row that would turn too short starting a little way in.
        // No stitch is short, and every row starts and ends within a
        // shortest stitch of the outline.
        for min in [3.0, 4.0, 5.0] {
            let mut p = params();
            p.min_stitch = min;
            assert_eq!(p.passes(), 1);
            let s = tatami(&sq, FillRule::NonZero, &p).remove(0);
            let shortest = s.windows(2).map(|w| w[0].dist(w[1])).fold(f64::INFINITY, f64::min);
            assert!(shortest >= min - 1e-9, "{min}: a {shortest} stitch");
            assert!(s.windows(2).all(|w| w[0].dist(w[1]) <= 30.0 + 1e-6), "{min}");
            for k in 0..40 {
                let y = (k as f64 + 0.5) * 2.5;
                let on: Vec<f64> = s.iter().filter(|q| (q.y - y).abs() < 1e-6).map(|q| q.x).collect();
                let (lo, hi) = on.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
                assert!(lo <= min && hi >= 100.0 - min, "{min}: row {k} from {lo} to {hi}");
            }
            // (Half the rows are sewn to the outline itself each side.)
            let at = |x: f64| s.iter().filter(|q| (q.x - x).abs() < 1e-6).count();
            assert!(at(0.0) >= 20 && at(100.0) >= 20, "{min}: {} {}", at(0.0), at(100.0));
        }
        // A section of one row, or two, has nowhere to go but the next row.
        let mut p = params();
        p.min_stitch = 4.0;
        let sliver = [vec![
            P::new(0.0, 0.0),
            P::new(100.0, 0.0),
            P::new(100.0, 4.0),
            P::new(0.0, 4.0),
        ]];
        let s = tatami(&sliver, FillRule::NonZero, &p).remove(0);
        assert!(s.len() >= 4 && s.iter().all(|q| q.y >= 0.0 && q.y <= 4.0));
    }

    #[test]
    fn rows_widened_for_pull_are_still_one_section() {
        // A stem 1.6 mm wide, its rows 0.3 mm apart and widened 0.3 mm a
        // side for pull (as on a knit): the rows end past the outline, and
        // are joined all the same. (Each used to be a section of its own.)
        let stem = [vec![
            P::new(0.0, 0.0),
            P::new(16.0, 0.0),
            P::new(16.0, 40.0),
            P::new(0.0, 40.0),
        ]];
        let mut p = params();
        p.spacing = 3.0;
        p.pull = 3.0;
        let plain = tatami(&stem, FillRule::NonZero, &p);
        assert_eq!(plain.len(), 1);
        // With a shortest stitch over twice as long as the rows are apart
        // (in passes), every row is still sewn from one side to the other.
        p.min_stitch = 7.0;
        let s = tatami(&stem, FillRule::NonZero, &p).remove(0);
        for k in 0..13 {
            let y = (k as f64 + 0.5) * 3.0;
            for x in [-3.0, 19.0] {
                assert!(
                    s.iter()
                        .any(|q| (q.x - x).abs() < 1e-6 && (q.y - y).abs() < 1e-6),
                    "row {k} reaches x = {x}"
                );
            }
        }
        assert!(s.windows(2).all(|w| w[0].dist(w[1]) >= 7.0 - 1e-9));
        // And the way from one pass to the next keeps to the stem's side.
        assert!(s.iter().all(|q| q.x >= -3.0 - 1e-6 && q.x <= 19.0 + 1e-6));
        assert!(
            s.windows(2)
                .filter(|w| (w[0].x - w[1].x).abs() < 1e-6)
                .all(|w| (w[0].y - w[1].y).abs() <= 15.0 + 1e-6),
            "no stitch up the side longer than five rows (a pass's turns are three)"
        );
        // Longer than the rows are apart, but not twice: one section, row
        // after row, no stitch short, each row from within a shortest
        // stitch of one side to within one of the other.
        p.min_stitch = 4.0;
        let s = tatami(&stem, FillRule::NonZero, &p);
        assert_eq!(s.len(), 1);
        assert!(s[0].windows(2).all(|w| w[0].dist(w[1]) >= 4.0 - 1e-9));
        for k in 0..13 {
            let y = (k as f64 + 0.5) * 3.0;
            let on: Vec<f64> = s[0].iter().filter(|q| (q.y - y).abs() < 1e-6).map(|q| q.x).collect();
            let (lo, hi) = on.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
            assert!(lo <= -3.0 + 4.0 && hi >= 19.0 - 4.0, "row {k} from {lo} to {hi}");
        }
    }

    #[test]
    fn rows_widened_for_pull_stop_short_of_a_slit_and_skip_a_neck() {
        // Two blocks side by side, a slit between: 0.2 mm wide, then 0.8.
        let block = |x0: f64, x1: f64| {
            vec![
                P::new(x0, 0.0),
                P::new(x1, 0.0),
                P::new(x1, 20.0),
                P::new(x0, 20.0),
            ]
        };
        let mut p = params();
        p.pull = 2.0;
        let ends = |slit: f64| -> (f64, f64) {
            let rings = [block(0.0, 50.0), block(50.0 + slit, 100.0)];
            let secs = tatami(&rings, FillRule::NonZero, &p);
            assert_eq!(secs.len(), 2, "slit {slit}: the sides stay apart");
            let left = secs
                .iter()
                .flatten()
                .filter(|q| q.x < 50.0 + slit * 0.5)
                .map(|q| q.x)
                .fold(f64::NEG_INFINITY, f64::max);
            let right = secs
                .iter()
                .flatten()
                .filter(|q| q.x > 50.0 + slit * 0.5)
                .map(|q| q.x)
                .fold(f64::INFINITY, f64::min);
            (left, right)
        };
        // Too narrow for both sides to widen: they keep to the outline.
        let (l, r) = ends(2.0);
        assert!(
            (l - 50.0).abs() < 1e-6 && (r - 52.0).abs() < 1e-6,
            "{l} {r}"
        );
        // Room enough: a full pull a side, a pull's width of cloth between.
        let (l, r) = ends(8.0);
        assert!(
            (l - 52.0).abs() < 1e-6 && (r - 56.0).abs() < 1e-6,
            "{l} {r}"
        );
        // And a strip narrower than a row may be isn't made sewable by
        // widening it: 0.6 mm, rows 2 mm apart (1 mm the shortest).
        p.spacing = 20.0;
        let strip = [vec![
            P::new(0.0, 0.0),
            P::new(6.0, 0.0),
            P::new(6.0, 200.0),
            P::new(0.0, 200.0),
        ]];
        assert!(tatami(&strip, FillRule::NonZero, &p).is_empty());
        p.pull = 0.0;
        p.spacing = 5.0;
        assert!(!tatami(&strip, FillRule::NonZero, &p).is_empty());
    }

    #[test]
    fn square_is_one_section_with_short_stitches() {
        let secs = tatami(&[square(0.0, 0.0, 100.0)], FillRule::NonZero, &params());
        assert_eq!(secs.len(), 1);
        let s = &secs[0];
        assert!(s.windows(2).all(|w| w[0].dist(w[1]) <= 30.0 + 1e-6));
        assert!(
            s.iter()
                .all(|p| p.x >= -1e-6 && p.x <= 100.0 + 1e-6 && p.y >= 0.0 && p.y <= 100.0)
        );
        // 40 rows at 0.25 mm in a 10 mm square.
        assert_eq!(
            s.iter()
                .filter(|p| p.x.abs() < 1e-6 || (p.x - 100.0).abs() < 1e-6)
                .count(),
            80
        );
    }

    #[test]
    fn hole_splits_into_sections_and_respects_evenodd() {
        let rings = vec![square(0.0, 0.0, 100.0), square(30.0, 30.0, 40.0)];
        let secs = tatami(&rings, FillRule::EvenOdd, &params());
        assert_eq!(secs.len(), 4, "top, left, right, bottom around the hole");
        for s in &secs {
            for p in s {
                assert!(
                    !(p.x > 31.0 && p.x < 69.0 && p.y > 31.0 && p.y < 69.0),
                    "stitch inside hole: {p:?}"
                );
            }
        }
    }

    #[test]
    fn angle_rotates_rows() {
        let mut p = params();
        p.angle = std::f64::consts::FRAC_PI_2;
        let secs = tatami(&[square(0.0, 0.0, 100.0)], FillRule::NonZero, &p);
        // Vertical rows: long runs keep x constant.
        let s = &secs[0];
        assert!(
            s.windows(2)
                .filter(|w| (w[0].x - w[1].x).abs() < 1e-6)
                .count()
                > s.len() / 2
        );
    }

    #[test]
    fn rows_follow_a_line_drawn_across_the_shape() {
        // A 40 × 60 mm block, and a line across it that rises 6 mm in the
        // middle: every stitch along a row runs the way the line does
        // there. (The block reaches further than the middle of the
        // line's bend: each row is the line moved across, not a parallel
        // of it, which would be bunched to a point there.)
        let block = vec![
            P::new(0.0, 0.0),
            P::new(400.0, 0.0),
            P::new(400.0, 600.0),
            P::new(0.0, 600.0),
        ];
        let line: Polyline = (0..=40)
            .map(|i| {
                let x = i as f64 * 10.0;
                P::new(x, 300.0 - 60.0 * (std::f64::consts::PI * x / 400.0).sin())
            })
            .collect();
        let slope = |x: f64| -(60.0 * std::f64::consts::PI / 400.0) * (std::f64::consts::PI * x / 400.0).cos();
        let p = params();
        let sections = guided(std::slice::from_ref(&block), FillRule::NonZero, &p, &line);
        // (More sections than a plain fill's one: the rows that bow up
        // out of the block's top are cut in two by it.)
        assert!(!sections.is_empty());
        let (mut seen, mut longest) = (0, 0.0f64);
        for w in sections.iter().flat_map(|s| s.windows(2)) {
            let d = w[1] - w[0];
            longest = longest.max(d.len());
            // (The stitches along a row: not the turns at its ends, nor
            // the way from one section to the next along the block's edge.)
            let on_edge = [0.0, 600.0].iter().any(|e| (w[0].y - e).abs() < 2.0 && (w[1].y - e).abs() < 2.0);
            if d.len() > 0.6 * p.len && !on_edge {
                let mid = w[0].lerp(w[1], 0.5);
                let want = slope(mid.x).atan();
                let got = (d.y / d.x).atan();
                assert!((got - want).abs() < 0.06, "at {mid:?}: {got:.2} for {want:.2}");
                seen += 1;
            }
            for q in [w[0], w[1]] {
                assert!(
                    q.x > -5.0 && q.x < 405.0 && q.y > -5.0 && q.y < 605.0,
                    "{q:?} is off the block"
                );
            }
        }
        assert!(seen > 500, "{seen}");
        assert!(longest <= p.len * 1.02, "no stitch longer than a plain fill's: {longest:.1}");
        // It covers the block: rows reach every side of it.
        let all: Vec<P> = sections.concat();
        for (lo, hi, of) in [
            (0.0, 6.0, |q: &P| q.x),
            (394.0, 400.0, |q: &P| q.x),
            (0.0, 6.0, |q: &P| q.y),
            (594.0, 600.0, |q: &P| q.y),
        ] as [(f64, f64, fn(&P) -> f64); 4]
        {
            assert!(all.iter().any(|q| of(q) >= lo && of(q) <= hi), "nothing from {lo} to {hi}");
        }
    }

    #[test]
    fn a_straight_line_gives_the_plain_fill_at_its_angle() {
        let block = vec![
            P::new(0.0, 0.0),
            P::new(400.0, 0.0),
            P::new(400.0, 300.0),
            P::new(0.0, 300.0),
        ];
        let line = vec![P::new(50.0, 40.0), P::new(350.0, 190.0)];
        let mut p = params();
        let followed = guided(std::slice::from_ref(&block), FillRule::NonZero, &p, &line);
        p.angle = (150.0f64).atan2(300.0);
        let plain = tatami(std::slice::from_ref(&block), FillRule::NonZero, &p);
        // (But for a needle point or two at a row's end, where the block's
        // sides, cut into pieces to be bent, are met a hair differently.)
        assert_eq!(followed.len(), plain.len());
        for (f, t) in followed.iter().zip(&plain) {
            assert!(f.len().abs_diff(t.len()) <= 4, "{} {}", f.len(), t.len());
            let astray = f.iter().filter(|a| t.iter().all(|b| a.dist(*b) > 1e-6)).count();
            assert!(astray <= 4, "{astray} needle points aren't the plain fill's");
        }
        // And a line with no length to follow is the fill as it's set.
        let dot = vec![P::new(50.0, 40.0), P::new(51.0, 40.0)];
        assert_eq!(guided(&[block], FillRule::NonZero, &p, &dot[..1]).len(), plain.len());
    }

    #[test]
    fn a_line_that_doubles_back_is_followed_straight_across_the_loop() {
        let block = vec![
            P::new(0.0, 0.0),
            P::new(400.0, 0.0),
            P::new(400.0, 300.0),
            P::new(0.0, 300.0),
        ];
        // Out, back a third of the way, and on.
        let line = vec![
            P::new(0.0, 150.0),
            P::new(250.0, 100.0),
            P::new(120.0, 200.0),
            P::new(400.0, 150.0),
        ];
        let p = params();
        let sections = guided(std::slice::from_ref(&block), FillRule::NonZero, &p, &line);
        assert!(!sections.is_empty());
        for w in sections.iter().flat_map(|s| s.windows(2)) {
            assert!(w[0].dist(w[1]) <= p.len * (1.0 + ALONG_TIGHT) * 1.02, "{:?}", w);
            assert!(w[1].x.is_finite() && w[1].y.is_finite());
            assert!(
                w[1].x > -5.0 && w[1].x < 405.0 && w[1].y > -5.0 && w[1].y < 305.0,
                "{:?} is off the block",
                w[1]
            );
        }
    }

    /// Part of a ring about the origin: from angle `a0` to `a1` (radians),
    /// `r0` to `r1` out.
    fn bow(r0: f64, r1: f64, a0: f64, a1: f64) -> Polyline {
        let n = 90;
        let at = |r: f64, k: usize| {
            let a = a0 + (a1 - a0) * k as f64 / n as f64;
            P::new(r * a.cos(), r * a.sin())
        };
        (0..=n).map(|k| at(r1, k)).chain((0..=n).rev().map(|k| at(r0, k))).collect()
    }

    #[test]
    fn rows_beside_a_side_that_wavers_run_along_it_in_one_piece() {
        // A horseshoe following a line that isn't quite its middle: 0.3 mm
        // out at one end, 0.3 mm in at the other, as a middle found from
        // the shape is out by a little. Its sides waver across the rows
        // that run beside them; each crossing would cut a row in two, and
        // the bits be pieces of thread of their own.
        let (a0, a1) = (0.3, 0.3 + 1.5 * std::f64::consts::PI);
        let shoe = bow(105.0, 215.0, a0, a1);
        let line: Polyline = (0..=60)
            .map(|k| {
                let t = k as f64 / 60.0;
                let (a, r) = (a0 + (a1 - a0) * t, 160.0 + 3.0 * (std::f64::consts::TAU * t).cos());
                P::new(r * a.cos(), r * a.sin())
            })
            .collect();
        let p = params();
        let sections = guided(std::slice::from_ref(&shoe), FillRule::NonZero, &p, &line);
        assert_eq!(sections.len(), 1, "{:?}", sections.iter().map(Vec::len).collect::<Vec<_>>());
        // On the horseshoe still, to its sides and no further.
        let radii = sections[0].iter().map(|q| q.len());
        let (lo, hi) = radii.fold((f64::MAX, 0.0f64), |m, r| (m.0.min(r), m.1.max(r)));
        assert!(lo > 104.0 && lo < 108.0 && hi < 216.0 && hi > 212.0, "{lo} to {hi}");
    }

    #[test]
    fn rows_go_round_a_bend_with_the_line_each_as_far_from_the_next_all_the_way() {
        // A horseshoe: 11 mm wide, round three quarters of a circle 16 mm
        // in radius. The line it follows is its own middle.
        let (a0, a1) = (0.3, 0.3 + 1.5 * std::f64::consts::PI);
        let shoe = bow(105.0, 215.0, a0, a1);
        let line: Polyline = (0..=60)
            .map(|k| {
                let a = a0 + (a1 - a0) * k as f64 / 60.0;
                P::new(160.0 * a.cos(), 160.0 * a.sin())
            })
            .collect();
        let p = params();
        let sections = guided(std::slice::from_ref(&shoe), FillRule::NonZero, &p, &line);
        assert!(!sections.is_empty());
        let (mut seen, mut longest) = (0, 0.0f64);
        let mut radii: Vec<f64> = Vec::new();
        for w in sections.iter().flat_map(|s| s.windows(2)) {
            let d = w[1] - w[0];
            longest = longest.max(d.len());
            for q in [w[0], w[1]] {
                assert!(q.len() > 104.0 && q.len() < 216.0, "{q:?} is off the horseshoe");
            }
            // A stitch along a row runs round the middle: square to the
            // way out from it. (Not the turns at a row's end, nor the way
            // along the horseshoe's flat ends.)
            let mid = w[0].lerp(w[1], 0.5);
            let round = (d.norm().dot(mid.norm())).abs() < 0.2;
            if d.len() > 0.5 * p.len && round {
                radii.extend([w[0].len(), w[1].len()]);
                seen += 1;
            }
        }
        assert!(seen > 400, "{seen}");
        assert!(
            longest <= p.len * (1.0 + ALONG_TIGHT) * 1.02,
            "a stitch on the outside of the bend is longer, but not by more than this: {longest:.1}"
        );
        // The rows: each one distance out, and each as far from the next
        // (2.5: a plain fill's spacing) wherever round the bend.
        radii.sort_by(f64::total_cmp);
        let mut rows: Vec<(f64, f64)> = Vec::new();
        for r in radii {
            match rows.last_mut() {
                Some((lo, hi)) if r - *hi < 1.0 => {
                    *hi = r;
                    let _ = lo;
                }
                _ => rows.push((r, r)),
            }
        }
        assert!(rows.len() > 35, "{} rows across 11 mm", rows.len());
        for w in rows.windows(2) {
            assert!(w[0].1 - w[0].0 < 0.8, "a row keeps its distance: {:?}", w[0]);
            let apart = w[1].0 - w[0].0;
            assert!((apart - p.spacing).abs() < 0.8, "rows {apart:.2} apart");
        }
    }

    #[test]
    fn rows_across_the_line_cross_it_all_the_way_round_a_bend() {
        // The horseshoe again, and the rows that lie under its fill: each
        // stitch runs out from the middle of the bend, across the rows
        // that go round it.
        let (a0, a1) = (0.3, 0.3 + 1.5 * std::f64::consts::PI);
        let shoe = bow(105.0, 215.0, a0, a1);
        let line: Polyline = (0..=60)
            .map(|k| {
                let a = a0 + (a1 - a0) * k as f64 / 60.0;
                P::new(160.0 * a.cos(), 160.0 * a.sin())
            })
            .collect();
        let p = FillParams { spacing: 20.0, texture: Texture { stagger: 1, ..Default::default() }, ..params() };
        let sections =
            guided_at(std::slice::from_ref(&shoe), FillRule::NonZero, &p, &line, std::f64::consts::FRAC_PI_2);
        let (mut out, mut all) = (0, 0);
        for w in sections.iter().flat_map(|s| s.windows(2)) {
            let d = w[1] - w[0];
            assert!(d.len() <= p.len * 1.02 + 1.0, "{:?}", w);
            assert!(w[1].len() > 104.0 && w[1].len() < 216.0, "{:?} is off the horseshoe", w[1]);
            // (A row's whole stitches: not the step from one row to the
            // next along the horseshoe's side.)
            if d.len() > 0.95 * p.len {
                all += 1;
                out += usize::from(d.norm().dot(w[0].lerp(w[1], 0.5).norm()).abs() > 0.95);
            }
        }
        assert!(all > 60 && out * 20 >= all * 19, "{out} of {all} stitches run out from the middle");
    }

    #[test]
    fn a_shape_wider_than_the_lines_bend_follows_the_line_eased() {
        // A 60 mm disc, and across it a U no wider than 12 mm: rows that
        // kept to the U would cross inside it. It's followed as far as it
        // can be, every stitch still on the disc.
        let disc: Polyline = (0..180)
            .map(|k| {
                let a = k as f64 / 180.0 * std::f64::consts::TAU;
                P::new(300.0 * a.cos(), 300.0 * a.sin())
            })
            .collect();
        let mut line: Polyline = vec![P::new(-60.0, -250.0), P::new(-60.0, 0.0)];
        line.extend((1..12).map(|k| {
            let a = std::f64::consts::PI * (1.0 - k as f64 / 12.0);
            P::new(60.0 * a.cos(), 60.0 * a.sin())
        }));
        line.extend([P::new(60.0, 0.0), P::new(60.0, -250.0)]);
        assert!(!leans_gently(&line));
        let p = params();
        let sections = guided(std::slice::from_ref(&disc), FillRule::NonZero, &p, &line);
        let stitches: usize = sections.iter().map(Vec::len).sum();
        assert!(stitches > 2000, "{stitches}");
        for w in sections.iter().flat_map(|s| s.windows(2)) {
            assert!(w[1].len() < 302.0, "{:?} is off the disc", w[1]);
            assert!(w[0].dist(w[1]) <= p.len * (1.0 + ALONG_TIGHT) * 1.02, "{:?}", w);
        }
    }
}

#[cfg(test)]
mod circle_tests {
    use super::*;

    #[test]
    fn circle_fill_stays_inside_as_one_section() {
        let ring: Polyline = (0..200)
            .map(|i| {
                let a = i as f64 / 200.0 * std::f64::consts::TAU;
                P::new(56.4 * a.cos(), 56.4 * a.sin())
            })
            .collect();
        let p = FillParams {
            angle: (-30f64).to_radians(),
            spacing: 2.5,
            len: 30.0,
            inset: 0.0,
            pull: 0.0,
            texture: Texture::default(),
            bottom_up: false,
            min_stitch: 0.0,
            origin: P::default(),
            pattern: None,
            pattern_only: None,
            fade: 0.0,
        };
        let secs = tatami(&[ring], FillRule::NonZero, &p);
        assert_eq!(secs.len(), 1);
        assert!(secs[0].iter().all(|q| q.len() <= 56.5));
        assert!(secs[0].windows(2).all(|w| w[0].dist(w[1]) <= 30.0 + 1e-6));
    }
}
