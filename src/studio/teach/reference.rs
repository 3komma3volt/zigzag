//! A picture to draw from: the shapes a lesson draws by hand, read off it.
//!
//! A teacher drawing something pictorial from coordinates alone draws it
//! stiffly; a digitizer draws over a picture. So a picture (generated, or
//! the person's own) is placed as a reference under the canvas by the
//! lesson's first step (File › Import Reference Image…), and
//! `reference_shapes` traces it out of sight and hands the teacher what's
//! in it as shapes a hand can draw: back to front, each with its thread,
//! a few points to click with Curvature (or the box to drag an Ellipse or
//! a Rectangle over), specks left out. Nothing in the design changes.
//!
//! The shapes are where the picture is once imported: its longer side
//! 80 mm, in the middle of the hoop ([`FRAME_MM`], as `poll_images` places
//! it), so what's drawn lands on the picture under it.

use super::*;
use serde_json::json;
use zigzag::geom::P;
use zigzag::svg::Geometry;

/// How long the reference picture's longer side is once imported (mm).
pub(crate) const FRAME_MM: f64 = 80.0;
/// The most shapes given, and the most points to click round one.
const MOST_SHAPES: usize = 40;
const MOST_POINTS: usize = 24;
/// The most for an edge those can't follow (fur, leaves): the drawing plan
/// clicks them over more than one step.
const FULL_POINTS: usize = 64;

/// What a shape is drawn with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Hint {
    Ellipse,
    Rectangle,
    /// Clicked point by point round its edge (Curvature), closed.
    Path,
    /// Clicked along it, open (a line of the picture).
    Line,
}

impl Hint {
    fn name(self) -> &'static str {
        match self {
            Hint::Ellipse => "ellipse",
            Hint::Rectangle => "rectangle",
            Hint::Path => "path",
            Hint::Line => "line",
        }
    }
}

/// One shape read off the picture.
#[derive(Clone, Debug)]
pub(crate) struct Read {
    pub(crate) color: [u8; 3],
    /// mm², of its outer edge.
    pub(crate) area: f64,
    /// Its box, mm: x0, y0, x1, y1.
    pub(crate) bbox: [f64; 4],
    pub(crate) hint: Hint,
    /// Points to click, mm, round its outer edge (or along a line).
    pub(crate) points: Vec<[f64; 2]>,
    /// Which of them are corners (Alt-click with Curvature), not smooth.
    pub(crate) corners: Vec<bool>,
    /// Its outer edge as traced (design units): what tells a repeat.
    pub(crate) outline: Vec<P>,
    /// The edge it's drawn by, where parts are cut from it after: round
    /// them all. (Else it's `outline`.)
    pub(crate) joined: Option<Vec<P>>,
    /// An earlier part it repeats (its index), and whether flipped side
    /// to side: Duplicate (and Flip Horizontal) and a drag, not drawn
    /// again.
    pub(crate) copy_of: Option<(usize, bool)>,
    /// A part behind it that it divides (its index), with the line it
    /// divides it along and a spot well inside the piece that's this
    /// part's (design units): drawn as that part cut with the Knife, not
    /// drawn again along the edge they share.
    pub(crate) cut: Option<(usize, Vec<P>, P)>,
    /// Drawn from an ellipse (its box, mm) with these parts added to it
    /// (points and corners to click, mm) and united: an ornament's oval
    /// and its loop. Empty extras with an `oval`: an ellipse alone.
    pub(crate) oval: Option<[f64; 4]>,
    pub(crate) extras: Vec<(Vec<[f64; 2]>, Vec<bool>, [f64; 2])>,
}

/// The ellipse with its axes along x and y that `ring` (design units) mostly
/// follows: the parts sticking out of it (an ornament's loop) left out of
/// the fit. Its middle and radii, and the share of the edge on it.
fn fit_oval(ring: &[P]) -> Option<(P, f64, f64, f64)> {
    let b = bounds(ring);
    let size = (b[2] - b[0]).hypot(b[3] - b[1]);
    let pts = resample(ring, (size / 300.0).max(0.5));
    if pts.len() < 20 {
        return None;
    }
    let mid = P::new((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let fit = |use_: &[P]| -> Option<(P, f64, f64)> {
        // A x² + C y² + D x + E y = 1 (about `mid`), by least squares.
        let mut m = [[0.0f64; 5]; 4];
        for p in use_ {
            let (x, y) = (p.x - mid.x, p.y - mid.y);
            let row = [x * x, y * y, x, y];
            for i in 0..4 {
                for j in 0..4 {
                    m[i][j] += row[i] * row[j];
                }
                m[i][4] += row[i];
            }
        }
        // (Gaussian elimination.)
        for c in 0..4 {
            let piv = (c..4).max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs()))?;
            m.swap(c, piv);
            if !m[c][c].is_finite() || m[c][c].abs() < 1e-12 {
                return None;
            }
            for r in 0..4 {
                if r != c {
                    let f = m[r][c] / m[c][c];
                    for k in c..5 {
                        m[r][k] -= f * m[c][k];
                    }
                }
            }
        }
        let (a, c, d, e) = (m[0][4] / m[0][0], m[1][4] / m[1][1], m[2][4] / m[2][2], m[3][4] / m[3][3]);
        if !(a.is_finite() && c.is_finite() && d.is_finite() && e.is_finite()) || a <= 0.0 || c <= 0.0 {
            return None;
        }
        let k = 1.0 + d * d / (4.0 * a) + e * e / (4.0 * c);
        if !k.is_finite() || k <= 0.0 {
            return None;
        }
        let (cx, cy, rx, ry) = (mid.x - d / (2.0 * a), mid.y - e / (2.0 * c), (k / a).sqrt(), (k / c).sqrt());
        if !(cx.is_finite() && cy.is_finite() && rx.is_finite() && ry.is_finite()) || rx <= 0.0 || ry <= 0.0 {
            return None;
        }
        Some((P::new(cx, cy), rx, ry))
    };
    let off = |p: P, (o, rx, ry): (P, f64, f64)| {
        let r = (((p.x - o.x) / rx).powi(2) + ((p.y - o.y) / ry).powi(2)).sqrt();
        (r - 1.0).abs() * rx.min(ry)
    };
    let mut kept = pts.clone();
    let mut e = fit(&kept)?;
    for _ in 0..5 {
        // The edge nearest the ellipse kept, what sticks out left out.
        let mut by: Vec<(f64, P)> = pts.iter().map(|&p| (off(p, e), p)).collect();
        by.sort_by(|a, b| a.0.total_cmp(&b.0));
        kept = by.iter().take(by.len() * 85 / 100).map(|x| x.1).collect();
        e = fit(&kept)?;
    }
    let tol = (e.1.min(e.2) * 0.03).max(4.0);
    let on = pts.iter().filter(|&&p| off(p, e) <= tol).count() as f64 / pts.len() as f64;
    Some((e.0, e.1, e.2, on))
}

/// `(o, rx, ry)` as a ring of `n` points (design units).
fn oval_ring(o: P, rx: f64, ry: f64, n: usize) -> Vec<P> {
    (0..n).map(|i| {
        let t = i as f64 / n as f64 * std::f64::consts::TAU;
        P::new(o.x + rx * t.cos(), o.y + ry * t.sin())
    }).collect()
}

/// How a closed part is drawn from shapes: an ellipse all round it, or an
/// ellipse with the few parts that stick out of it (each overlapping it a
/// little, to be united with it): the ellipse's box (design units) and the
/// extras' rings. None where it isn't so (it's traced point by point).
fn from_shapes(ring: &[P]) -> Option<([f64; 4], Vec<Vec<P>>)> {
    let (o, rx, ry, on) = fit_oval(ring)?;
    let oval = oval_ring(o, rx, ry, 180);
    let whole = area(ring);
    let box_ = [o.x - rx, o.y - ry, o.x + rx, o.y + ry];
    use zigzag::geom::FillRule::NonZero;
    let over = zigzag::boolean::difference(&[oval.clone()], NonZero, &[ring.to_vec()]);
    let over: f64 = over.iter().map(|r| area(r)).sum();
    // An ellipse all round it.
    if on >= 0.95 && over <= whole * 0.03 {
        return Some((box_, Vec::new()));
    }
    // Most of it an ellipse, with a part or two sticking out of it.
    if on < 0.7 || over > whole * 0.04 {
        return None;
    }
    let out = zigzag::boolean::difference(&[ring.to_vec()], NonZero, &[oval.clone()]);
    let mut extras: Vec<Vec<P>> = out
        .into_iter()
        .filter(|r| area(r) >= whole * 0.01 && inside(r).is_some_and(|p| within(ring, p) && !within(&oval, p)))
        .collect();
    if extras.is_empty() || extras.len() > 3 {
        return None;
    }
    // (Into the ellipse a little where they meet it, so that united they
    // make one shape, with nothing but what the part has; bounded for tiny
    // ovals so the overlap doesn't engulf the ellipse.)
    let reach = (rx.min(ry) * 0.06).clamp(8.0, 30.0).min(rx.min(ry) * 0.4);
    for e in &mut extras {
        let grown = zigzag::boolean::offset(&[e.clone()], NonZero, reach);
        let inside = zigzag::boolean::pathfinder(
            &[(grown, NonZero), (vec![ring.to_vec()], NonZero)],
            zigzag::boolean::PathOp::Intersect,
        );
        if let Some(r) = inside
            .into_iter()
            .filter(|r| r.len() >= 3 && area(r) > 0.0)
            .max_by(|a, b| area(a).total_cmp(&area(b)))
        {
            *e = r;
        }
    }
    Some((box_, extras))
}

/// How far a cut runs on past the outline it parts (design units).
const CLEAR: f64 = 20.0;

/// Whether `p` is inside `ring` (even-odd).
fn within(ring: &[P], p: P) -> bool {
    let n = ring.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Parts that divide one behind them: a part that lies on another, runs
/// along that one's edge for a stretch and crosses it from edge to edge
/// once (a bird's belly on its body, a band across a wing). Such a part
/// is that one cut in two, along the stretch of its own edge that lies
/// inside it: drawn whole, then parted with the Knife, the edge they
/// share drawn once. (An island inside another, an eye, crosses nothing:
/// it's drawn on top.)
///
/// Or two parts that meet edge to edge (a breast beside a body): drawn as
/// one outline round both, which is then parted along the edge they share,
/// the later part the piece cut off. The earlier one's points are then
/// round both.
fn find_cuts(shapes: &mut [Read]) {
    let mut joined: Vec<Option<Vec<P>>> = vec![None; shapes.len()];
    let mut copied = vec![false; shapes.len()];
    for s in shapes.iter() {
        if let Some((of, _)) = s.copy_of {
            copied[of] = true;
        }
    }
    for j in 0..shapes.len() {
        // (A part that's a shape of its own, an ellipse or a rectangle, is
        // drawn with its tool, on top: simpler than a cut.)
        let simple = |r: &Read| matches!(r.hint, Hint::Ellipse | Hint::Rectangle) && r.extras.is_empty();
        if shapes[j].copy_of.is_some() || shapes[j].outline.len() < 3 || joined[j].is_some() || simple(&shapes[j]) {
            continue;
        }
        let usable = |i: usize| shapes[i].outline.len() >= 3 && shapes[i].copy_of.is_none() && shapes[i].cut.is_none();
        // The part nearest behind it that it divides.
        let on = (0..j).rev().filter(|&i| usable(i) && shapes[j].area < shapes[i].area * 0.9).find_map(|i| {
            divides(&shapes[i].outline, &shapes[j].outline).map(|(line, piece)| (i, line, piece))
        });
        if on.is_some() {
            shapes[j].cut = on;
            continue;
        }
        // Or one behind it that it meets along the longest edge: of the
        // two, the larger is drawn, taking in the smaller, which is then cut
        // off it (a fish's tail off its body, wherever it is in the order).
        let beside = (0..j)
            .filter(|&i| usable(i))
            .filter_map(|i| {
                let (base, piece) = if shapes[i].area >= shapes[j].area { (i, j) } else { (j, i) };
                // (A part a later one copies keeps its own outline: the copy is
                // placed from its bounds.)
                if copied[base] || joined[piece].is_some() || shapes[base].cut.is_some() || shapes[piece].cut.is_some() || simple(&shapes[piece]) {
                    return None;
                }
                let whole = joined[base].clone().unwrap_or_else(|| shapes[base].outline.clone());
                meets(&shapes[base].outline, &shapes[piece].outline, &whole)
                    .map(|(len, line, at, both)| (len, base, piece, line, at, both))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, base, piece, line, at, both)) = beside {
            shapes[piece].cut = Some((base, line, at));
            joined[base] = Some(both);
        }
    }
    // The parts others were joined to: their points round all of them.
    for (i, both) in joined.into_iter().enumerate() {
        if let Some(both) = both {
            let (pts, corners) = fit_points(&both);
            let b = bounds(&both);
            shapes[i].points = pts.iter().map(|p| [p.x / 10.0, p.y / 10.0]).collect();
            shapes[i].corners = corners;
            shapes[i].bbox = b.map(|v| v / 10.0);
            shapes[i].hint = Hint::Path;
            shapes[i].oval = None;
            shapes[i].extras.clear();
            shapes[i].joined = Some(both);
        }
    }
}

/// Where `front` meets `back` edge to edge (rings, design units; `whole`
/// is `back` with the parts already joined to it): how long the edge they
/// share is, the line along it to cut (run on past the outline round both
/// at its ends), a spot well inside `front`'s piece, and the outline round
/// `whole` and `front` together. None where they share no single long edge
/// or don't join into one outline.
fn meets(back: &[P], front: &[P], whole: &[P]) -> Option<(f64, Vec<P>, P, Vec<P>)> {
    let f = bounds(front);
    let fsize = (f[2] - f[0]).hypot(f[3] - f[1]);
    let near = (fsize * 0.015).max(5.0);
    let mut edge = back.to_vec();
    edge.push(back[0]);
    let ring = resample(front, (fsize / 240.0).max(1.0));
    let n = ring.len();
    if n < 12 {
        return None;
    }
    let along: Vec<bool> = ring.iter().map(|&p| to_polyline(p, &edge) <= near).collect();
    let count = along.iter().filter(|a| **a).count();
    // Along it for a stretch, and off it for most of the rest (beside it,
    // not on it).
    let on = ring.iter().zip(&along).filter(|(p, a)| !**a && within(back, **p)).count();
    if count * 12 < n || count * 10 > n * 8 || on * 10 > n {
        return None;
    }
    // In one run along it (short breaks bridged).
    let starts: Vec<usize> = (0..n).filter(|&i| along[i] && !along[(i + n - 1) % n]).collect();
    let mut runs: Vec<(usize, usize)> =
        starts.iter().map(|&s| (s, (0..n).take_while(|k| along[(s + k) % n]).count())).collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.1));
    let &(s, len) = runs.first()?;
    if len * 14 < n || runs.get(1).is_some_and(|r| r.1 * 3 > len) {
        return None;
    }
    // The two as one outline: grown a little to close the hairline the
    // trace leaves between them, joined, and shrunk back.
    let grow = near * 0.5;
    let fat = |r: &[P]| zigzag::boolean::offset(&[r.to_vec()], zigzag::geom::FillRule::NonZero, grow);
    let both = zigzag::boolean::union(&[(fat(whole), zigzag::geom::FillRule::NonZero), (fat(front), zigzag::geom::FillRule::NonZero)]);
    let both = zigzag::boolean::offset(&both, zigzag::geom::FillRule::NonZero, -grow);
    // (Its outer edge: what's left are holes in it, drawn over later.)
    let both = both.into_iter().max_by(|a, b| area(a).total_cmp(&area(b)))?;
    let both = &both;
    if !within(both, inside(front)?) || !within(both, inside(whole)?) {
        return None;
    }
    let mut line: Vec<P> = (0..len).map(|k| ring[(s + k) % n]).collect();
    let mut out = both.clone();
    out.push(both[0]);
    let reach = |a: P, b: P| -> Option<P> {
        let (dx, dy) = (a.x - b.x, a.y - b.y);
        let l = dx.hypot(dy);
        if l == 0.0 {
            return None;
        }
        (1..=40).map(|k| k as f64 * 5.0).find_map(|d| {
            let q = P::new(a.x + dx / l * d, a.y + dy / l * d);
            (!within(both, q) && to_polyline(q, &out) > CLEAR).then_some(q)
        })
    };
    let k = (line.len() / 8).max(1).min(line.len() - 1);
    let first = reach(line[0], line[k])?;
    let last = reach(line[line.len() - 1], line[line.len() - 1 - k])?;
    line.insert(0, first);
    line.push(last);
    let mut tol = 2.0;
    let line = loop {
        let l = zigzag::design::simplify_line(&line, tol);
        if l.len() <= 24 || tol > fsize {
            break l;
        }
        tol *= 1.5;
    };
    let piece = inside(front).filter(|p| within(both, *p))?;
    let long: f64 = (0..len.saturating_sub(1)).map(|k| ring[(s + k) % n].dist(ring[(s + k + 1) % n])).sum();
    Some((long, line, piece, both.clone()))
}

/// Where `front` divides `back` (both rings, design units): the line to cut
/// `back` along, run on past its edge at both ends, and a spot well inside
/// `front`'s piece. None where it doesn't (it's off `back`, an island in
/// it, or crosses it more than once).
fn divides(back: &[P], front: &[P]) -> Option<(Vec<P>, P)> {
    let b = bounds(back);
    let size = (b[2] - b[0]).hypot(b[3] - b[1]);
    let near = (size * 0.012).max(5.0);
    let mut edge = back.to_vec();
    edge.push(back[0]);
    let f = bounds(front);
    let fsize = (f[2] - f[0]).hypot(f[3] - f[1]);
    let ring = resample(front, (fsize / 240.0).max(1.0));
    let n = ring.len();
    if n < 12 {
        return None;
    }
    // Each point of its edge: along the back part's edge, inside it, or off it.
    #[derive(Clone, Copy, PartialEq)]
    enum At {
        Edge,
        In,
        Off,
    }
    let at: Vec<At> = ring
        .iter()
        .map(|&p| {
            if to_polyline(p, &edge) <= near {
                At::Edge
            } else if within(back, p) {
                At::In
            } else {
                At::Off
            }
        })
        .collect();
    let count = |k: At| at.iter().filter(|a| **a == k).count();
    // On it, and along its edge for a stretch.
    if count(At::Off) * 20 > n || count(At::Edge) * 7 < n || count(At::In) * 10 < n {
        return None;
    }
    // Inside it in one run (round the ring): where that begins.
    let starts: Vec<usize> = (0..n).filter(|&i| at[i] == At::In && at[(i + n - 1) % n] != At::In).collect();
    // (A run of a few points is the edge wavering, not a crossing.)
    let runs: Vec<(usize, usize)> = starts
        .iter()
        .map(|&s| (s, (0..n).take_while(|k| at[(s + k) % n] == At::In).count()))
        .filter(|&(_, len)| len * 25 >= n)
        .collect();
    let [(s, len)] = runs[..] else { return None };
    let mut line: Vec<P> = (0..len).map(|k| ring[(s + k) % n]).collect();
    // On past the edge at both ends, so the cut parts it all the way.
    let reach = |a: P, b: P| -> Option<P> {
        let (dx, dy) = (a.x - b.x, a.y - b.y);
        let l = dx.hypot(dy);
        if l == 0.0 {
            return None;
        }
        (1..=40).map(|k| k as f64 * 5.0).find_map(|d| {
            let q = P::new(a.x + dx / l * d, a.y + dy / l * d);
            // (2 mm clear: the outline as drawn strays up to about a
            // millimetre from the traced one.)
            (!within(back, q) && to_polyline(q, &edge) > CLEAR).then_some(q)
        })
    };
    let k = (line.len() / 8).max(1).min(line.len() - 1);
    let first = reach(line[0], line[k])?;
    let last = reach(line[line.len() - 1], line[line.len() - 1 - k])?;
    line.insert(0, first);
    line.push(last);
    let mut tol = 2.0;
    let line = loop {
        let l = zigzag::design::simplify_line(&line, tol);
        if l.len() <= 24 || tol > size {
            break l;
        }
        tol *= 1.5;
    };
    let piece = inside(front).filter(|p| within(back, *p))?;
    Some((line, piece))
}


/// A point well inside `ring` (design units): the middle of the widest
/// stretch across it at the height of its box's middle (or near it), where
/// a press takes the part and a drag moves it.
fn inside(ring: &[P]) -> Option<P> {
    let b = bounds(ring);
    let n = ring.len();
    let mut best: Option<(f64, P)> = None;
    for k in [0.5, 0.4, 0.6, 0.3, 0.7] {
        let y = b[1] + (b[3] - b[1]) * k;
        let mut xs: Vec<f64> = (0..n)
            .filter_map(|i| {
                let (a, c) = (ring[i], ring[(i + 1) % n]);
                ((a.y <= y) != (c.y <= y)).then(|| a.x + (y - a.y) / (c.y - a.y) * (c.x - a.x))
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        for w in xs.chunks(2) {
            if let [x0, x1] = w
                && best.is_none_or(|(len, _)| x1 - x0 > len)
            {
                best = Some((x1 - x0, P::new((x0 + x1) / 2.0, y)));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// `ring`, `n` points evenly along it, about its middle.
fn sample(ring: &[P], n: usize) -> Vec<P> {
    let m = ring.len();
    let segs: Vec<f64> = (0..m).map(|i| ring[i].dist(ring[(i + 1) % m])).collect();
    let total: f64 = segs.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let b = bounds(ring);
    let c = P::new((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let mut out = Vec::with_capacity(n);
    let (mut i, mut walked) = (0, 0.0);
    for k in 0..n {
        let at = total * k as f64 / n as f64;
        while i + 1 < m && walked + segs[i] < at {
            walked += segs[i];
            i += 1;
        }
        let t = if segs[i] > 0.0 { (at - walked) / segs[i] } else { 0.0 };
        let (a, b) = (ring[i], ring[(i + 1) % m]);
        out.push(P::new(a.x + (b.x - a.x) * t - c.x, a.y + (b.y - a.y) * t - c.y));
    }
    out
}

/// How far apart two outlines (about their middles) are, on average, as a
/// part of their size: 0 for the same shape.
fn apart(a: &[P], b: &[P], size: f64) -> f64 {
    let near = |p: &P, q: &[P]| q.iter().map(|r| p.dist(*r)).fold(f64::MAX, f64::min);
    let d = a.iter().map(|p| near(p, b)).sum::<f64>() / a.len() as f64 + b.iter().map(|p| near(p, a)).sum::<f64>() / b.len() as f64;
    d / 2.0 / size.max(1.0)
}

/// Mark the parts that repeat an earlier one of the same color (one eye,
/// the other; a shoe and its pair): the same shape, or the same flipped
/// side to side.
fn find_copies(shapes: &mut [Read]) {
    const N: usize = 48;
    let outlines: Vec<Vec<P>> = shapes.iter().map(|s| sample(&s.outline, N)).collect();
    for i in 0..shapes.len() {
        if outlines[i].is_empty() {
            continue;
        }
        let bi = shapes[i].bbox;
        let (wi, hi) = (bi[2] - bi[0], bi[3] - bi[1]);
        let near = |a: f64, b: f64| (a - b).abs() <= 0.15 * a.max(b);
        let found = (0..i).find_map(|j| {
            let bj = shapes[j].bbox;
            let (wj, hj) = (bj[2] - bj[0], bj[3] - bj[1]);
            if shapes[j].copy_of.is_some()
                || shapes[j].color != shapes[i].color
                || outlines[j].is_empty()
                || !near(wi, wj)
                || !near(hi, hj)
                || !near(shapes[i].area, shapes[j].area)
            {
                return None;
            }
            let size = (wi.hypot(hi) * 10.0).max(1.0);
            let same = apart(&outlines[i], &outlines[j], size);
            let flipped: Vec<P> = outlines[j].iter().map(|p| P::new(-p.x, p.y)).collect();
            let mirror = apart(&outlines[i], &flipped, size);
            let best = same.min(mirror);
            (best < 0.05).then_some((j, mirror < same * 0.7))
        });
        shapes[i].copy_of = found;
    }
}

/// Which of `pts` the edge turns sharply at: corners, where Curvature's
/// smooth points would round it off (a tail's tip, an ear's point).
fn corners_of(pts: &[P], closed: bool) -> Vec<bool> {
    let n = pts.len();
    (0..n)
        .map(|i| {
            if !closed && (i == 0 || i + 1 == n) {
                return false;
            }
            let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (u, v) = (P::new(b.x - a.x, b.y - a.y), P::new(c.x - b.x, c.y - b.y));
            let (lu, lv) = (u.x.hypot(u.y), v.x.hypot(v.y));
            if lu == 0.0 || lv == 0.0 {
                return false;
            }
            let cos = ((u.x * v.x + u.y * v.y) / (lu * lv)).clamp(-1.0, 1.0);
            cos.acos() > 62f64.to_radians()
        })
        .collect()
}

fn area(ring: &[P]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        .abs()
        / 2.0
}

fn bounds(points: &[P]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in points {
        b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
    b
}

/// What a ring is drawn with: its own tool where it's (nearly) an ellipse
/// or a rectangle with its box's sides, else point by point.
fn hint_of(ring: &[P], a: f64, b: [f64; 4]) -> Hint {
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    if w <= 0.0 || h <= 0.0 {
        return Hint::Path;
    }
    let fill = a / (w * h);
    if fill > 0.93 {
        return Hint::Rectangle;
    }
    let (cx, cy, rx, ry) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, w / 2.0, h / 2.0);
    let round = ring.iter().all(|p| {
        let r = ((p.x - cx) / rx).powi(2) + ((p.y - cy) / ry).powi(2);
        (0.8..=1.2).contains(&r)
    });
    if round && (fill - std::f64::consts::FRAC_PI_4).abs() < 0.04 {
        return Hint::Ellipse;
    }
    Hint::Path
}

/// `ring` (design units) as a few points to click: simplified harder until
/// there are few enough, and no fewer than a shape keeps its form with.
fn few(ring: &[P], closed: bool) -> Vec<P> {
    let b = bounds(ring);
    let size = (b[2] - b[0]).hypot(b[3] - b[1]);
    let mut tol = (size * 0.012).max(4.0);
    loop {
        let out = if closed {
            zigzag::boolean::simplify_rings(&[ring.to_vec()], tol).into_iter().next().unwrap_or_default()
        } else {
            zigzag::design::simplify_line(ring, tol)
        };
        let out = apart_enough(out, size, closed);
        if out.len() <= MOST_POINTS || tol > size {
            return if out.len() >= if closed { 3 } else { 2 } { out } else { ring.to_vec() };
        }
        tol *= 1.4;
    }
}

/// `ring` (design units, closed) as points to click with Curvature, and
/// which of them are corners: the points the tool's own curve through them
/// ([`zigzag::bezier::curvature_spline`]) follows the edge with. The
/// corners are found on the edge itself (where it turns sharply within a
/// short stretch), then a point goes in where the curve strays furthest
/// from the edge, until it keeps within [`stray_allowed`] or there are
/// [`MOST_POINTS`]. Points are kept far enough apart to click one by one.
/// (Points picked as a simplified polygon's corners, as they were, are the
/// wrong points for a curve through them: it bulged and dipped between
/// them, and turns of that rough polygon were taken for corners.)
pub(super) fn fit_points(ring: &[P]) -> (Vec<P>, Vec<bool>) {
    fit_most(ring, MOST_POINTS)
}

/// The same, with as many points more as it takes for the curve to stay by
/// an edge with more corners than one step can click.
pub(super) fn fit_closely(ring: &[P]) -> (Vec<P>, Vec<bool>) {
    let b = bounds(ring);
    let near = stray_allowed((b[2] - b[0]).hypot(b[3] - b[1])) * 2.0;
    let mut fit = fit_points(ring);
    for most in [MOST_POINTS * 3 / 2, MOST_POINTS * 2, FULL_POINTS] {
        if stray(ring, &fit.0, &fit.1) <= near {
            break;
        }
        fit = fit_most(ring, most);
    }
    fit
}

fn fit_most(ring: &[P], most: usize) -> (Vec<P>, Vec<bool>) {
    let b = bounds(ring);
    let size = (b[2] - b[0]).hypot(b[3] - b[1]);
    let dense = resample(ring, (size / 500.0).max(0.5));
    let n = dense.len();
    if n < 12 {
        let pts = few(ring, true);
        let corners = corners_of(&pts, true);
        return (pts, corners);
    }
    let gap = click_gap(size);
    let tol = stray_allowed(size);
    // Corners on the edge itself, the sharpest first, none closer to
    // another than a click allows.
    let mut chosen: Vec<(usize, bool)> = Vec::new();
    for i in edge_corners(&dense, size) {
        if chosen.len() >= most {
            break;
        }
        if chosen.iter().all(|&(j, _)| dense[j].dist(dense[i]) >= gap) {
            chosen.push((i, true));
        }
    }
    // At least four to start from, spread along the edge between them.
    let mut k = 0;
    while chosen.len() < 4 && k < 8 {
        let i = k * n / 8;
        if chosen.iter().all(|&(j, _)| dense[j].dist(dense[i]) >= gap) {
            chosen.push((i, false));
        }
        k += 1;
    }
    if chosen.len() < 3 {
        let pts = few(ring, true);
        let corners = corners_of(&pts, true);
        return (pts, corners);
    }
    while chosen.len() < most {
        chosen.sort_by_key(|&(i, _)| i);
        let m = chosen.len();
        let pts: Vec<(P, bool)> = chosen.iter().map(|&(i, c)| (dense[i], c)).collect();
        let sp = zigzag::bezier::curvature_spline(&pts, true);
        let mut worst: Option<(f64, usize)> = None;
        for k in 0..m {
            let (a, z) = (chosen[k].0, chosen[(k + 1) % m].0);
            let span = span_of(&dense, a, z);
            let span_pts: Vec<P> = span.iter().map(|&j| dense[j]).collect();
            let curve = zigzag::bezier::sample(&sp.cubic(k, (k + 1) % m), 32);
            let mut span_dev = 0.0f64;
            let mut best_j: Option<(f64, usize)> = None;
            for (&j, &p) in span.iter().zip(&span_pts) {
                let d = to_polyline(p, &curve);
                if d > span_dev {
                    span_dev = d;
                }
                if best_j.is_none_or(|(bd, _)| d > bd)
                    && chosen.iter().all(|&(c, _)| dense[c].dist(p) >= gap)
                {
                    best_j = Some((d, j));
                }
            }
            let Some((_, j)) = best_j else { continue };
            let dev = span_dev.max(curve.iter().map(|&q| to_polyline(q, &span_pts)).fold(0.0, f64::max));
            if dev <= tol || worst.is_some_and(|(w, _)| w >= dev) {
                continue;
            }
            worst = Some((dev, j));
        }
        match worst {
            Some((_, j)) => chosen.push((j, false)),
            None => break,
        }
    }
    chosen.sort_by_key(|&(i, _)| i);
    settle(&dense, &mut chosen, gap);
    (chosen.iter().map(|&(i, _)| dense[i]).collect(), chosen.iter().map(|&(_, c)| c).collect())
}

/// How far the curve through `chosen` strays from `dense` along span `k`
/// (from point `k` to the next), and each span's, given the curve `sp`.
fn span_stray(dense: &[P], chosen: &[(usize, bool)], sp: &zigzag::bezier::SubPath, k: usize) -> f64 {
    let m = chosen.len();
    let span: Vec<P> = span_of(dense, chosen[k].0, chosen[(k + 1) % m].0).into_iter().map(|j| dense[j]).collect();
    let curve = zigzag::bezier::sample(&sp.cubic(k, (k + 1) % m), 32);
    let a = span.iter().map(|&p| to_polyline(p, &curve)).fold(0.0, f64::max);
    let b = curve.iter().map(|&q| to_polyline(q, &span)).fold(0.0, f64::max);
    a.max(b)
}

/// Each smooth point slid along the edge to where the curve near it strays
/// least (a point moves the curve on the two spans either side of it, and
/// its neighbours' curves through it), a few rounds: what the points can
/// do once there are as many as a step can click.
fn settle(dense: &[P], chosen: &mut [(usize, bool)], gap: f64) {
    let (n, m) = (dense.len(), chosen.len());
    if m < 4 {
        return;
    }
    let spline = |c: &[(usize, bool)]| {
        let pts: Vec<(P, bool)> = c.iter().map(|&(i, k)| (dense[i], k)).collect();
        zigzag::bezier::curvature_spline(&pts, true)
    };
    let near = |c: &[(usize, bool)], sp: &zigzag::bezier::SubPath, k: usize| {
        (0..4).map(|d| span_stray(dense, c, sp, (k + m - 2 + d) % m)).fold(0.0, f64::max)
    };
    for _ in 0..4 {
        let mut moved = false;
        for k in 0..m {
            if chosen[k].1 {
                continue;
            }
            let (prev, next) = (chosen[(k + m - 1) % m].0, chosen[(k + 1) % m].0);
            // (As far as halfway to either neighbour along the edge.)
            let room_back = (chosen[k].0 + n - prev) % n / 2;
            let room_on = (next + n - chosen[k].0) % n / 2;
            let mut best = near(chosen, &spline(chosen), k);
            let start = chosen[k].0;
            for f in [-0.75, -0.5, -0.3, -0.15, 0.15, 0.3, 0.5, 0.75] {
                let shift = if f < 0.0 { -(room_back as f64 * -f) } else { room_on as f64 * f } as isize;
                if shift == 0 {
                    continue;
                }
                let j = (start as isize + shift).rem_euclid(n as isize) as usize;
                if chosen.iter().enumerate().any(|(o, &(c, _))| o != k && dense[c].dist(dense[j]) < gap) {
                    continue;
                }
                let was = chosen[k].0;
                chosen[k].0 = j;
                let d = near(chosen, &spline(chosen), k);
                if d < best - 1e-6 {
                    best = d;
                    moved = true;
                } else {
                    chosen[k].0 = was;
                }
            }
        }
        if !moved {
            break;
        }
    }
}

/// How close together two points can be and still be clicked apart (a
/// click within a few pixels of a point takes it), at the zoom a part of
/// this size is drawn at; design units.
fn click_gap(size: f64) -> f64 {
    (size * 0.06).clamp(4.0, 15.0)
}

/// How far the drawn curve may stray from the picture's edge: 0.3 mm, or
/// a little more on a large part; design units.
fn stray_allowed(size: f64) -> f64 {
    (size * 0.004).max(3.0)
}

/// How far Curvature's curve through `points` strays from `ring` at most
/// (design units): from the edge to the curve, or the curve to the edge.
pub(crate) fn stray(ring: &[P], points: &[P], corners: &[bool]) -> f64 {
    let pts: Vec<(P, bool)> = points.iter().copied().zip(corners.iter().copied()).collect();
    let sp = zigzag::bezier::curvature_spline(&pts, true);
    let m = pts.len();
    let curve: Vec<P> = (0..m).flat_map(|k| zigzag::bezier::sample(&sp.cubic(k, (k + 1) % m), 32)).collect();
    let mut edge = ring.to_vec();
    edge.push(ring[0]);
    let a = ring.iter().map(|&p| to_polyline(p, &curve)).fold(0.0, f64::max);
    let b = curve.iter().map(|&q| to_polyline(q, &edge)).fold(0.0, f64::max);
    a.max(b)
}

/// `ring` walked round at even steps of `step`.
fn resample(ring: &[P], step: f64) -> Vec<P> {
    if ring.is_empty() || !(step.is_finite() && step > 0.0) {
        return Vec::new();
    }
    let n = ring.len();
    let mut out = vec![ring[0]];
    let mut carry = 0.0;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let len = a.dist(b);
        if len <= 1e-12 {
            continue;
        }
        let mut t = step - carry;
        while t <= len {
            out.push(P::new(a.x + (b.x - a.x) * t / len, a.y + (b.y - a.y) * t / len));
            t += step;
        }
        carry = (len - (t - step)).clamp(0.0, step);
    }
    if out.len() > 1 && out.last().is_some_and(|l| l.dist(out[0]) < step * 0.5) {
        out.pop();
    }
    out
}

/// The indices of `dense` from `a` to `z`, both in, round the ring.
fn span_of(dense: &[P], a: usize, z: usize) -> Vec<usize> {
    let n = dense.len();
    let len = (z + n - a) % n;
    (0..=len).map(|k| (a + k) % n).collect()
}

/// The distance from `q` to the polyline `line`.
fn to_polyline(q: P, line: &[P]) -> f64 {
    if line.is_empty() {
        return f64::MAX;
    }
    if line.len() == 1 {
        return q.dist(line[0]);
    }
    line.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let l2 = dx * dx + dy * dy;
            let t = if l2 == 0.0 { 0.0 } else { (((q.x - a.x) * dx + (q.y - a.y) * dy) / l2).clamp(0.0, 1.0) };
            let (px, py) = (a.x + dx * t - q.x, a.y + dy * t - q.y);
            px * px + py * py
        })
        .fold(f64::MAX, f64::min)
        .sqrt()
}

/// Where the edge `dense` (evenly spaced, closed) turns sharply: the turn
/// over a short stretch either side (3% of the part's size) over 55°, the
/// sharpest of each run of such points; sharpest first.
fn edge_corners(dense: &[P], size: f64) -> Vec<usize> {
    let n = dense.len();
    if n < 12 {
        return Vec::new();
    }
    let step = dense[0].dist(dense[1 % n]).max(1e-9);
    let w = ((size * 0.03 / step).round() as usize).clamp(2, n / 6);
    let turn = |i: usize| {
        let (a, b, c) = (dense[(i + n - w) % n], dense[i], dense[(i + w) % n]);
        let (u, v) = (P::new(b.x - a.x, b.y - a.y), P::new(c.x - b.x, c.y - b.y));
        let (lu, lv) = (u.x.hypot(u.y), v.x.hypot(v.y));
        if lu == 0.0 || lv == 0.0 {
            return 0.0;
        }
        ((u.x * v.x + u.y * v.y) / (lu * lv)).clamp(-1.0, 1.0).acos()
    };
    let turns: Vec<f64> = (0..n).map(turn).collect();
    let sharp = 55f64.to_radians();
    let mut out: Vec<usize> = (0..n)
        .filter(|&i| turns[i] > sharp && (1..=w).all(|d| turns[i] >= turns[(i + d) % n] && turns[i] > turns[(i + n - d) % n]))
        .collect();
    out.sort_by(|&a, &b| turns[b].total_cmp(&turns[a]));
    out
}

/// Points far enough apart to click one by one: a click within a few
/// pixels of a point already placed takes that point instead of adding
/// one, and one near the first closes the shape there. As far apart as a
/// part's size allows at the zoom it's drawn at (a small one is drawn in
/// close).
fn apart_enough(pts: Vec<P>, size: f64, closed: bool) -> Vec<P> {
    let gap = click_gap(size);
    let mut out: Vec<P> = Vec::with_capacity(pts.len());
    for p in pts {
        let crowded = out.iter().any(|q| q.dist(p) < gap);
        if !crowded {
            out.push(p);
        }
    }
    // (Nor near the first, at the end of a closed one.)
    if closed {
        while out.len() > 3 && out.last().is_some_and(|l| l.dist(out[0]) < 2.0 * gap) {
            out.pop();
        }
    }
    out
}

/// The shapes in the picture `image`, as the lesson draws them: back to
/// front, the largest `most` of them (and how many smaller were left out).
pub(crate) fn read(image: &zigzag::trace::Image, colors: Option<u32>, most: usize) -> Result<(Vec<Read>, usize, [f64; 2]), String> {
    let (w, h) = image.size();
    let k = FRAME_MM / w.max(h).max(1) as f64;
    let size = [w as f64 * k, h as f64 * k];
    // (White kept: the white of an eye is a part. The background is left
    // out below, as the shape that's the whole picture.)
    let mut o = zigzag::trace::TraceOptions { width_mm: size[0], stacked: true, remove_background: false, ..Default::default() };
    if let Some(n) = colors {
        o.colors = n;
    }
    let t = zigzag::trace::trace(image, &o).map_err(|e| format!("{e:#}"))?;
    // Parse the traced SVG directly in image-canvas coordinates and center the
    // canvas at (0, 0) rather than rescaling to the shapes' own bounding box
    // (which shifts/stretches transparent PNGs off the reference image).
    let (raw_shapes, tree) = zigzag::svg::load_with_tree(t.svg.as_bytes()).map_err(|e| format!("{e:#}"))?;
    let center = P::new(
        f64::from(tree.size().width()) * zigzag::svg::PX_TO_UNITS * 0.5,
        f64::from(tree.size().height()) * zigzag::svg::PX_TO_UNITS * 0.5,
    );
    enum Raw {
        Fill { color: [u8; 3], outer: Vec<P>, area_u: f64, bounds_u: [f64; 4] },
        Stroke { color: [u8; 3], line: Vec<P>, closed: bool, area_mm2: f64, bounds_u: [f64; 4] },
    }
    impl Raw {
        fn area_mm2(&self) -> f64 {
            match self {
                Raw::Fill { area_u, .. } => area_u / 100.0,
                Raw::Stroke { area_mm2, .. } => *area_mm2,
            }
        }
        fn bbox_mm(&self) -> [f64; 4] {
            let b = match self {
                Raw::Fill { bounds_u, .. } | Raw::Stroke { bounds_u, .. } => bounds_u,
            };
            b.map(|v| v / 10.0)
        }
    }
    let shift = |pts: &[P]| -> Vec<P> { pts.iter().map(|p| P::new(p.x - center.x, p.y - center.y)).collect() };
    let mut candidates: Vec<Raw> = Vec::new();
    for s in &raw_shapes {
        match &s.geometry {
            Geometry::Fill { rings, .. } => {
                // (Its outer edge: a hole in it is drawn over by what's in
                // front of it, back to front.)
                let Some(outer) = rings.iter().max_by(|a, b| area(a).total_cmp(&area(b))) else { continue };
                if outer.len() < 3 {
                    continue;
                }
                let outer = shift(outer);
                let area_u = area(&outer);
                let bounds_u = bounds(&outer);
                candidates.push(Raw::Fill { color: s.color, outer, area_u, bounds_u });
            }
            Geometry::Stroke { lines, width } => {
                for (line, closed) in lines {
                    if line.len() < 2 {
                        continue;
                    }
                    let line = shift(line);
                    let bounds_u = bounds(&line);
                    let long: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
                    candidates.push(Raw::Stroke {
                        color: s.color,
                        line,
                        closed: *closed,
                        area_mm2: long * width / 100.0,
                        bounds_u,
                    });
                }
            }
        }
    }
    // Filter out the picture's full-frame background, specks, and shapes past
    // `most` BEFORE running expensive ellipse fitting and spline optimization.
    candidates.retain(|r| {
        let b = r.bbox_mm();
        b[2] - b[0] < size[0] * 0.97 || b[3] - b[1] < size[1] * 0.97
    });
    // A small highlight can be quite distinct even when it accounts for
    // a tiny fraction of a large background fill. The tracer already
    // filters sub-millimetre specks. Rank by area and cap the part count.
    let mut by_size: Vec<usize> = (0..candidates.len()).collect();
    by_size.sort_by(|&a, &b| candidates[b].area_mm2().total_cmp(&candidates[a].area_mm2()));
    let keep: std::collections::HashSet<usize> =
        by_size.into_iter().take(most).filter(|&i| candidates[i].area_mm2() >= 1.0).collect();
    let left_out = candidates.len() - keep.len();
    let mut shapes: Vec<Read> = Vec::with_capacity(keep.len());
    for (i, raw) in candidates.into_iter().enumerate() {
        if !keep.contains(&i) {
            continue;
        }
        match raw {
            Raw::Fill { color, outer, area_u, bounds_u } => {
                let hint = hint_of(&outer, area_u, bounds_u);
                // Built up from an ellipse where it is one, or nearly (its
                // few parts sticking out added and united); else clicked
                // round point by point.
                let shaped = if hint == Hint::Rectangle { None } else { from_shapes(&outer) };
                let hint = if shaped.is_some() { Hint::Ellipse } else { hint };
                let (points, corners) = match hint {
                    Hint::Ellipse | Hint::Rectangle => (Vec::new(), Vec::new()),
                    _ => fit_points(&outer),
                };
                let oval = shaped.as_ref().map(|(b, _)| b.map(|v| v / 10.0));
                let extras: Vec<(Vec<[f64; 2]>, Vec<bool>, [f64; 2])> = shaped
                    .map(|(_, extras)| {
                        extras
                            .iter()
                            .map(|e| {
                                let (pts, c) = fit_points(e);
                                let at = inside(e).unwrap_or(pts[0]);
                                (pts.iter().map(|p| [p.x / 10.0, p.y / 10.0]).collect(), c, [at.x / 10.0, at.y / 10.0])
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                shapes.push(Read {
                    color,
                    area: area_u / 100.0,
                    bbox: bounds_u.map(|v| v / 10.0),
                    hint,
                    corners,
                    points: points.iter().map(|p| [p.x / 10.0, p.y / 10.0]).collect(),
                    outline: outer,
                    joined: None,
                    copy_of: None,
                    cut: None,
                    oval,
                    extras,
                });
            }
            Raw::Stroke { color, line, closed, area_mm2, bounds_u } => {
                // (A closed one is drawn with Curvature; an open one
                // with the Pen, straight from click to click.)
                let (points, corners) = if closed {
                    fit_points(&line)
                } else {
                    let pts = few(&line, false);
                    let c = corners_of(&pts, false);
                    (pts, c)
                };
                shapes.push(Read {
                    color,
                    area: area_mm2,
                    bbox: bounds_u.map(|v| v / 10.0),
                    hint: if closed { Hint::Path } else { Hint::Line },
                    corners,
                    points: points.iter().map(|p| [p.x / 10.0, p.y / 10.0]).collect(),
                    outline: Vec::new(),
                    joined: None,
                    copy_of: None,
                    cut: None,
                    oval: None,
                    extras: Vec::new(),
                });
            }
        }
    }
    find_copies(&mut shapes);
    find_cuts(&mut shapes);
    Ok((shapes, left_out, size))
}

impl Studio {
    /// `reference_shapes`: what's in a picture, as shapes to draw over it
    /// by hand. Reads; changes nothing.
    pub(crate) fn tool_reference_shapes(&mut self, args: &Value) -> Result<crate::mcp::ToolResult, String> {
        let path = match args.get("path").and_then(Value::as_str).map(std::path::PathBuf::from) {
            Some(p) if p.is_absolute() => p,
            _ => return Err("path must be the picture's absolute path".into()),
        };
        match std::fs::metadata(&path) {
            Ok(m) if !m.is_file() => return Err(format!("{} isn't a file", path.display())),
            Ok(m) if m.len() > 32 << 20 => return Err(format!("{} is too big (over 32 MB)", path.display())),
            Err(e) => return Err(format!("couldn't read {}: {e}", path.display())),
            _ => {}
        }
        let colors = match args.get("colors").and_then(Value::as_u64) {
            Some(n) if (2..=10).contains(&n) => Some(n as u32),
            Some(_) => return Err("colors must be 2–10 (or leave it out to find them)".into()),
            None => None,
        };
        let most = args.get("most").and_then(Value::as_u64).map_or(24, |n| (n as usize).clamp(1, MOST_SHAPES));
        let bytes = std::fs::read(&path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
        let image = zigzag::trace::Image::decode(&bytes).map_err(|e| format!("{e:#}"))?;
        let (shapes, left_out, size) = read(&image, colors, most)?;
        // Each color by the thread the picker has nearest it, by the name
        // a lesson clicks it by.
        let threads = self.palettes.colors(self.palettes.source, self.brand);
        let nearest = |c: [u8; 3]| -> Option<String> {
            threads
                .iter()
                // (As the eye tells them apart: by RGB distance a red-brown
                // was nearest an olive green.)
                .min_by(|(a, _), (b, _)| {
                    zigzag::formats::perceptual_distance(*a, c).total_cmp(&zigzag::formats::perceptual_distance(*b, c))
                })
                .map(|(_, n)| n.clone())
        };
        let r = |v: f64| (v * 10.0).round() / 10.0;
        let list: Vec<Value> = shapes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut v = json!({
                    "n": i + 1,
                    "draw": s.hint.name(),
                    "color": format!("#{:02x}{:02x}{:02x}", s.color[0], s.color[1], s.color[2]),
                    "thread": nearest(s.color),
                    "box_mm": s.oval.unwrap_or(s.bbox).map(r),
                    "area_mm2": r(s.area),
                });
                // A repeat: the part it copies, duplicated (and flipped)
                // and dragged here, not drawn again.
                if let Some((j, flip)) = s.copy_of {
                    // From a point inside the copy (as it comes, a few mm
                    // off the part it copies, flipped if it's to be) to the
                    // same point of this part. A flip is about the box's
                    // middle, so the point flips across it too.
                    let c = |b: [f64; 4]| P::new((b[0] + b[2]) / 2.0 * 10.0, (b[1] + b[3]) / 2.0 * 10.0);
                    let (cj, ci) = (c(shapes[j].bbox), c(s.bbox));
                    let mut at = inside(&shapes[j].outline).unwrap_or(cj);
                    if flip {
                        at.x = 2.0 * cj.x - at.x;
                    }
                    let dup = crate::layout::DUPLICATE_OFFSET;
                    let to = P::new(at.x - cj.x + ci.x, at.y - cj.y + ci.y);
                    v["copy_of"] = json!(j + 1);
                    if flip {
                        v["flip"] = json!("horizontal");
                    }
                    v["drag_from_mm"] = json!([r((at.x + dup) / 10.0), r((at.y + dup) / 10.0)]);
                    v["drag_to_mm"] = json!([r(to.x / 10.0), r(to.y / 10.0)]);
                    return v;
                }
                if let Some((of, line, piece)) = &s.cut {
                    v["cuts"] = json!(of + 1);
                    v["cut_mm"] = json!(line.iter().map(|p| [r(p.x / 10.0), r(p.y / 10.0)]).collect::<Vec<_>>());
                    v["piece_mm"] = json!([r(piece.x / 10.0), r(piece.y / 10.0)]);
                    return v;
                }
                // Built up from shapes: the ellipse, and what's added to it.
                if !s.extras.is_empty() {
                    v["add"] = json!(s
                        .extras
                        .iter()
                        .map(|(pts, corners, at)| {
                            let mut a = json!({ "points_mm": pts.iter().map(|p| [r(p[0]), r(p[1])]).collect::<Vec<_>>(), "inside_mm": [r(at[0]), r(at[1])] });
                            let c: Vec<usize> = corners.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i + 1).collect();
                            if !c.is_empty() {
                                a["corner_points"] = json!(c);
                            }
                            a
                        })
                        .collect::<Vec<_>>());
                }
                if !s.points.is_empty() {
                    v["points_mm"] = json!(s.points.iter().map(|p| [r(p[0]), r(p[1])]).collect::<Vec<_>>());
                    let corners: Vec<usize> = s.corners.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i + 1).collect();
                    if !corners.is_empty() {
                        v["corner_points"] = json!(corners);
                    }
                }
                v
            })
            .collect();
        let drawing = self.prepare_drawing(&path, &shapes, &list);
        // (The person sees it now, not when the lesson's written.)
        self.show_early(&path, self.session.rec);
        Ok(crate::mcp::ToolResult::json(&json!({
            "reference_drawing": drawing,
            "picture_mm": [r(size[0]), r(size[1])],
            "where": format!(
                "Where the picture is once a lesson step imports it (File › Import Reference Image…, with `file`): {} mm on its longer side, in the middle of the hoop, locked and faded under the drawing. The shapes below are in the same mm, so what's drawn at them lands on the picture.",
                FRAME_MM
            ),
            "shapes": list,
            "left_out": left_out,
            "how": "For a full drawing, use teach with the reference_drawing id and captions as described above. It draws every part with real tools. For a custom lesson only, draw them in this order, back to front: what's in front covers the edges and holes of what's behind. `ellipse`: the Ellipse tool, a drag from box_mm's first corner to its second; with `add`, it's built up from that ellipse, as a hand would: draw the ellipse, then each part in `add` with Curvature (its points_mm, corner_points as for a path, closed on its first point; with Deselect All before each), then, straight away, select the ellipse and those parts together (the Select tool, a click at the middle of box_mm, then a click with \"shift\": true at each part's inside_mm) and Unite, the first of the Pathfinder buttons the Transform panel has with two or more selected ({\"click\": {\"label\": \"Unite\", \"panel\": \"Transform\"}}), which makes them one shape; then its thread. Say in the step that it's built from an ellipse (\"The ornament: an ellipse, its loop added and united\"). `rectangle`: the Rectangle tool, the same. `path`: the Curvature tool, a click at each of points_mm in order (with \"alt\": true at those corner_points numbers, counted from 1: a corner, where a plain click would round it off), then a plain click on the first point again to close it. `line`: the Pen tool, a click at each point, then Escape. A part under about 12 mm across: draw the view in on its box first ({\"zoom\": {\"mm\": its middle, \"across_mm\": twice its size}}), or its points are too close together to click apart, and {\"menu\": \"View › Zoom to Fit\"} after. A part with `copy_of` is that part again: don't draw it, show the shortcut. Click the part it copies with Select, Edit › Duplicate (the copy comes selected, a few mm down and right), Object › Flip Horizontal where `flip` says, then drag the copy from drag_from_mm to drag_to_mm; say in the step that it's a copy (\"The other eye: a copy of the first\"). A part with `cuts` is a piece of that part, as a practised hand makes it: don't draw it, and don't draw the edge they share twice. Cut it out of that part with the Knife straight after drawing that part, in the same step or the next, while that part is still selected from its drawing (its thread picked, the picker still open: no Escape, no Deselect All before the cut, or the Knife cuts everything its line crosses): the Knife tool, then one drag from cut_mm's first point through the rest to its last ({\"drag\": {\"from\": {\"mm\": first}, \"via\": [{\"mm\": …}, …], \"to\": {\"mm\": last}}}); then Edit › Deselect All, the Select tool, a click at piece_mm (the new piece), its thread, and Escape. Say in the step that the part is cut from the one it's on (\"The belly: cut from the body with the Knife\"). Where several parts cut the same one, make all their cuts one after another first (the pieces stay selected between them, so each cut parts what it crosses of that part alone), and only then click each new piece for its thread. Each one is selected when it's drawn: give it its thread at once (Thread Color, then `thread` by name), then Edit › Deselect All before the next. Click every point given, in order: they're placed so Curvature's curve through them follows the picture's edge, and leaving some out puts lumps in it. Merge parts of one color that touch where it reads better as one piece, and leave out what's too small to sew. A closed shape is drawn as a Fill already: don't give a step to Fill; a stitch type gets a step only where a part needs another (a narrow band as Satin), once the drawing's done."
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A teardrop 40 mm long (design units): round at one end, a sharp tip
    /// at the other, as an edge traced off a picture.
    fn teardrop() -> Vec<P> {
        (0..720)
            .map(|i| {
                let t = i as f64 / 720.0 * std::f64::consts::TAU;
                // (x from -200 to 200; the tip at x = 200, where y pinches to 0.)
                let x = 200.0 * t.cos();
                let y = 120.0 * t.sin() * ((1.0 - t.cos()) / 2.0).powf(0.8);
                P::new(x, y)
            })
            .collect()
    }

    /// A rectangle `[x0, y0, x1, y1]` (design units) as a traced edge.
    fn boxed(b: [f64; 4]) -> Vec<P> {
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        let mut out = Vec::new();
        for k in 0..200 {
            out.push(P::new(b[0] + w * k as f64 / 200.0, b[1]));
        }
        for k in 0..100 {
            out.push(P::new(b[2], b[1] + h * k as f64 / 100.0));
        }
        for k in 0..200 {
            out.push(P::new(b[2] - w * k as f64 / 200.0, b[3]));
        }
        for k in 0..100 {
            out.push(P::new(b[0], b[3] - h * k as f64 / 100.0));
        }
        out
    }

    /// Two parts edge to edge are one outline cut along the edge they
    /// share; a band across a part is that part cut along the band's edge
    /// inside it; an island inside a part cuts nothing.
    #[test]
    fn parts_that_meet_or_cross_another_are_cut_from_it() {
        let read = |outline: Vec<P>| {
            let b = bounds(&outline);
            Read {
                color: [0, 0, 0],
                area: area(&outline) / 100.0,
                bbox: b.map(|v| v / 10.0),
                hint: Hint::Path,
                points: Vec::new(),
                corners: Vec::new(),
                outline,
                joined: None,
                copy_of: None,
                cut: None,
                oval: None,
                extras: Vec::new(),
            }
        };
        // A body, 40 x 20 mm, and a belly under it, 40 x 10, edge to edge.
        let mut beside = vec![read(boxed([-200.0, -100.0, 200.0, 100.0])), read(boxed([-200.0, 100.0, 200.0, 200.0]))];
        find_cuts(&mut beside);
        let (of, line, piece) = beside[1].cut.clone().expect("the belly is cut from the body");
        assert_eq!(of, 0);
        // Along the shared edge (y = 100), from past one side to past the other.
        // (It may bend a little at its ends, where the edge meets the
        // outline's corners.)
        assert!(line.iter().all(|p| (p.y - 100.0).abs() < 12.0), "{line:?}");
        assert!(line.first().unwrap().x.min(line.last().unwrap().x) < -210.0 && line.first().unwrap().x.max(line.last().unwrap().x) > 210.0);
        assert!(piece.y > 100.0 && piece.y < 200.0);
        // The body's points are round both now.
        assert!(beside[0].bbox[3] > 19.0, "{:?}", beside[0].bbox);
        // A band across a wing, on it.
        let mut across = vec![read(boxed([-200.0, -100.0, 200.0, 100.0])), read(boxed([-60.0, -100.0, 60.0, 100.0]))];
        find_cuts(&mut across);
        assert!(across[1].cut.is_none(), "a band from edge to edge is two cuts, not one: drawn on top");
        let mut side = vec![read(boxed([-200.0, -100.0, 200.0, 100.0])), read(boxed([60.0, -100.0, 200.0, 100.0]))];
        find_cuts(&mut side);
        let (of, line, _) = side[1].cut.clone().expect("the wing's tip cut off");
        assert_eq!(of, 0);
        assert!(line.iter().all(|p| (p.x - 60.0).abs() < 12.0), "along x = 60: {line:?}");
        // An eye inside a face.
        let mut eye = vec![read(boxed([-200.0, -100.0, 200.0, 100.0])), read(boxed([-20.0, -20.0, 20.0, 20.0]))];
        find_cuts(&mut eye);
        assert!(eye[1].cut.is_none());
    }

    #[test]
    fn a_shapes_points_draw_its_edge_with_curvature_and_its_tip_is_a_corner() {
        let ring = teardrop();
        let (pts, corners) = fit_points(&ring);
        // Curvature's curve through them keeps to the edge (0.3 mm)…
        assert!(stray(&ring, &pts, &corners) <= 3.0, "{}", stray(&ring, &pts, &corners));
        // …which the polygon's corners did not.
        let old = few(&ring, true);
        assert!(stray(&ring, &old, &corners_of(&old, true)) > 3.0);
        // The tip is the one corner; the round end is smooth.
        let tips: Vec<P> = pts.iter().zip(&corners).filter(|(_, c)| **c).map(|(p, _)| *p).collect();
        assert_eq!(tips.len(), 1, "{tips:?}");
        assert!(tips[0].dist(P::new(200.0, 0.0)) < 5.0, "{tips:?}");
        // Few enough to click, far enough apart to click one by one.
        assert!(pts.len() <= MOST_POINTS);
        for (i, a) in pts.iter().enumerate() {
            for b in &pts[i + 1..] {
                assert!(a.dist(*b) >= click_gap(400.0f64.hypot(240.0)) - 1e-9);
            }
        }
    }

    /// A picture of a dark disc on a light ground, a red bar on the disc:
    /// read as the whole disc (an ellipse) and the bar in front of it, at
    /// 80 mm, not as pieces that meet edge to edge.
    #[test]
    fn a_picture_is_read_as_shapes_to_draw_back_to_front() {
        let (w, h) = (400u32, 300u32);
        let mut pix = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
        let rgba = pix.data_mut();
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f64, y as f64);
                let in_disc = ((fx - 200.0) / 100.0).powi(2) + ((fy - 150.0) / 100.0).powi(2) <= 1.0;
                let in_bar = (140.0..260.0).contains(&fx) && (190.0..215.0).contains(&fy);
                let c: [u8; 3] = if in_bar {
                    [200, 40, 40]
                } else if in_disc {
                    [40, 60, 90]
                } else {
                    [235, 230, 220]
                };
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        let png = pix.encode_png().unwrap();
        let img = zigzag::trace::Image::decode(&png).unwrap();
        let (shapes, _, size) = read(&img, Some(3), 24).unwrap();
        assert_eq!(size, [80.0, 60.0]);
        assert!(shapes.len() >= 2, "{shapes:?}");
        // The disc: 40 mm across, in the middle, an ellipse.
        let disc = shapes.iter().position(|s| s.color[2] > 70 && s.color[0] < 80).expect("the disc");
        let d = &shapes[disc];
        assert!((d.bbox[2] - d.bbox[0] - 40.0).abs() < 2.0 && (d.bbox[0] + d.bbox[2]).abs() < 2.0, "{d:?}");
        assert_eq!(d.hint, Hint::Ellipse, "{d:?}");
        // The bar, in front of it: later in the list, a rectangle.
        let bar = shapes.iter().position(|s| s.color[0] > 150 && s.color[1] < 90).expect("the bar");
        assert!(bar > disc, "{shapes:?}");
        assert_eq!(shapes[bar].hint, Hint::Rectangle, "{:?}", shapes[bar]);
        for s in &shapes {
            assert!(s.points.len() <= MOST_POINTS);
        }
    }

    fn png_of(svg: &str, w: u32, h: u32) -> zigzag::trace::Image {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
        let mut pix = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
        resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pix.as_mut());
        zigzag::trace::Image::decode(&pix.encode_png().unwrap()).unwrap()
    }

    /// Parts that repeat an earlier one are marked as its copies, flipped
    /// where they're its mirror: two eyes, a pair of boots.
    #[test]
    fn repeated_parts_are_copies_not_drawn_again() {
        let img = png_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="400">
                <rect width="600" height="400" fill="#ffffff"/>
                <circle cx="200" cy="120" r="30" fill="#24303d"/>
                <circle cx="400" cy="120" r="30" fill="#24303d"/>
                <path d="M120 260 L220 260 L220 300 L180 330 L120 330 Z" fill="#8a4a20"/>
                <path d="M480 260 L380 260 L380 300 L420 330 L480 330 Z" fill="#8a4a20"/>
            </svg>"##,
            600,
            400,
        );
        let (shapes, _, _) = read(&img, Some(3), 24).unwrap();
        assert_eq!(shapes.len(), 4, "{shapes:?}");
        let eyes: Vec<&Read> = shapes.iter().filter(|s| s.color[2] > s.color[0]).collect();
        let boots: Vec<&Read> = shapes.iter().filter(|s| s.color[0] > s.color[2]).collect();
        assert_eq!(eyes.iter().filter(|s| s.copy_of.is_some()).count(), 1, "{eyes:?}");
        assert!(eyes.iter().all(|s| s.copy_of.is_none_or(|(_, flip)| !flip)), "a round eye isn't flipped");
        let copy = boots.iter().find_map(|s| s.copy_of).expect("one boot copies the other");
        assert!(copy.1, "the other boot is the first flipped");
    }

    /// The points of a part are far enough apart to click one by one, and
    /// none but the closing click is near the first.
    #[test]
    fn points_are_far_enough_apart_to_click() {
        let img = png_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800">
                <rect width="800" height="800" fill="#ffffff"/>
                <path d="M100 400 Q150 100 400 120 Q700 140 690 420 Q600 700 380 690 L372 682 L366 690 Q130 660 100 400 Z" fill="#5b8e25"/>
            </svg>"##,
            800,
            800,
        );
        let (shapes, _, _) = read(&img, Some(2), 24).unwrap();
        let s = &shapes[0];
        let size = (s.bbox[2] - s.bbox[0]).hypot(s.bbox[3] - s.bbox[1]);
        let gap = (size * 0.06).clamp(0.4, 1.5);
        for (i, a) in s.points.iter().enumerate() {
            for b in &s.points[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= gap - 1e-6, "{a:?} {b:?} in {:?}", s.points);
            }
        }
    }

    #[test]
    fn small_ring_and_duplicate_vertices_never_panic_or_produce_nan() {
        // Tiny closed diamond whose resample yields 8..=11 points (previously panicked in edge_corners clamp(2, 1)).
        let tiny = vec![
            P::new(0.0, -1.2),
            P::new(1.2, 0.0),
            P::new(0.0, 1.2),
            P::new(-1.2, 0.0),
        ];
        let (pts, corners) = fit_points(&tiny);
        assert!(pts.len() >= 3 && pts.len() <= MOST_POINTS);
        assert_eq!(pts.len(), corners.len());
        assert!(pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()));

        // Consecutive duplicate vertices must not cause 0/0 NaN in resample.
        let dup = vec![
            P::new(0.0, 0.0),
            P::new(0.0, 0.0),
            P::new(10.0, 0.0),
            P::new(10.0, 0.0),
            P::new(10.0, 10.0),
            P::new(0.0, 10.0),
        ];
        let res = resample(&dup, 2.5);
        assert!(!res.is_empty());
        assert!(res.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{res:?}");
    }

    #[test]
    fn transparent_png_keeps_canvas_coordinates_and_subject() {
        // Red circle of radius 60 px centered in a 400x400 transparent PNG (no background rect).
        // On an 80x80 mm canvas, diameter 120 px = 24 mm, centered at (0, 0).
        let img = png_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">
                <circle cx="200" cy="200" r="60" fill="#d03030"/>
            </svg>"##,
            400,
            400,
        );
        let (shapes, _, size) = read(&img, Some(2), 24).unwrap();
        assert_eq!(size, [80.0, 80.0]);
        assert_eq!(shapes.len(), 1, "subject must not be stretched and dropped as background: {shapes:?}");
        let b = shapes[0].bbox;
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        assert!((w - 24.0).abs() < 2.0 && (h - 24.0).abs() < 2.0, "expected ~24x24 mm, got {b:?}");
        assert!((b[0] + b[2]).abs() < 2.0 && (b[1] + b[3]).abs() < 2.0, "expected centered at (0,0), got {b:?}");
    }

}

#[cfg(test)]
mod measure {
    use super::*;

    /// (Looking only) ZIGZAG_REF_IMAGES: which parts cut which.
    #[test]
    #[ignore]
    fn which_parts_cut_which() {
        let Ok(list) = std::env::var("ZIGZAG_REF_IMAGES") else { return };
        for path in list.split(':') {
            let image = zigzag::trace::Image::decode(&std::fs::read(path).unwrap()).unwrap();
            let (shapes, _, _) = read(&image, Some(6), 16).unwrap();
            println!("{path}");
            for (i, s) in shapes.iter().enumerate() {
                let size = ((s.bbox[2] - s.bbox[0]).hypot(s.bbox[3] - s.bbox[1]) * 10.0).round() / 10.0;
                match &s.cut {
                    Some((of, line, piece)) => println!("  {:2} {:?} {size} mm  CUTS {} along {} points, piece at {:?}", i + 1, s.color, of + 1, line.len(), [piece.x / 10.0, piece.y / 10.0]),
                    None => println!("  {:2} {:?} {size} mm {:?} {} pts, {} added", i + 1, s.color, s.hint, s.points.len(), s.extras.len()),
                }
            }
        }
    }

    /// (Measuring only) ZIGZAG_REF_IMAGES=a.png:b.png: each picture's shapes,
    /// how far Curvature's curve strays from the edge with the old points
    /// and the new.
    #[test]
    #[ignore]
    fn old_and_new_points_stray() {
        let Ok(list) = std::env::var("ZIGZAG_REF_IMAGES") else { return };
        for path in list.split(':') {
            let image = zigzag::trace::Image::decode(&std::fs::read(path).unwrap()).unwrap();
            let t = std::time::Instant::now();
            let (shapes, _, _) = read(&image, Some(6), 24).unwrap();
            println!("{path} read in {:.2} s", t.elapsed().as_secs_f64());
            let (mut wo, mut wn) = (0.0f64, 0.0f64);
            for (i, s) in shapes.iter().enumerate() {
                if s.hint != Hint::Path || s.outline.is_empty() {
                    continue;
                }
                let old = few(&s.outline, true);
                let oc = corners_of(&old, true);
                let (new, nc) = fit_points(&s.outline);
                let (so, sn) = (stray(&s.outline, &old, &oc) / 10.0, stray(&s.outline, &new, &nc) / 10.0);
                let size = (s.bbox[2] - s.bbox[0]).hypot(s.bbox[3] - s.bbox[1]);
                wo = wo.max(so);
                wn = wn.max(sn);
                println!(
                    "  {i:2} {:5.1} mm  old {:2} pts {:2} corners stray {so:5.2} mm   new {:2} pts {:2} corners stray {sn:5.2} mm",
                    size, old.len(), oc.iter().filter(|c| **c).count(), new.len(), nc.iter().filter(|c| **c).count()
                );
            }
            println!("  worst: old {wo:.2} mm, new {wn:.2} mm");
        }
    }
}
