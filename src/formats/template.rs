//! The printable template: the line drawn around the embroidery, and the
//! sheet it goes on.

use crate::boolean;
use crate::design::Design;
use crate::formats::pdf::{self, Align, Mark, Sheet};
use crate::geom::{Bounds, FillRule, P, Polyline};

/// Space left between the stitches and the line, by default (mm).
pub const MARGIN_DEFAULT_MM: f64 = 2.0;
/// The most space the window offers between the stitches and the line (mm).
pub const MARGIN_MAX_MM: f64 = 10.0;
/// Radius of the rounded corners of the line (mm).
pub const CORNER_MM: f64 = 2.0;
/// How wide a stitch line is taken to be (mm).
const LINE_MM: f64 = 0.4;
/// A `Design` unit is a tenth of a millimetre.
const UNIT_MM: f64 = 0.1;

/// The box round the stitches ([`Design::bounds`]), in mm.
pub fn stitch_bounds(d: &Design) -> Bounds {
    let b = d.bounds();
    if b.is_empty() {
        return b;
    }
    Bounds { min: b.min * UNIT_MM, max: b.max * UNIT_MM }
}

/// The shape of the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outline {
    /// Follows the stitches.
    #[default]
    Contour,
    /// The box round the whole embroidery.
    Rectangle,
}

/// The area the line has to keep clear of: every run, and every crossing in
/// plain sight (bridges, blends, routes), 0.4 mm wide with round ends, merged.
/// Worked out once per design (the window keeps the result). In mm.
pub fn stitch_area(d: &Design) -> Vec<Polyline> {
    let mm = |pts: &[P]| pts.iter().map(|&p| p * UNIT_MM).collect::<Polyline>();
    let runs = d.blocks.iter().flat_map(|b| b.runs.iter().map(|r| mm(&r.pts)));
    let bridges = d.bridges.iter().map(|&(a, b)| mm(&[a, b]));
    let ways = d.blends.iter().map(|w| mm(w)).chain(d.routes.iter().map(|(_, w)| mm(w)));
    let parts: Vec<_> = runs
        .chain(bridges)
        .chain(ways)
        .map(|line| (boolean::brush_area(&line, LINE_MM), FillRule::NonZero))
        .collect();
    boolean::union(&parts)
}

/// Each run with its thread's colour, in mm: what the sheet draws in colour.
pub fn stitch_lines(d: &Design) -> Vec<([u8; 3], Polyline)> {
    d.blocks
        .iter()
        .flat_map(|b| b.runs.iter().map(|r| (b.color, r.pts.iter().map(|&p| p * UNIT_MM).collect())))
        .collect()
}

/// Only the outer rings (no holes), in mm.
pub fn outline(area: &[Polyline], bounds: Bounds, shape: Outline, margin_mm: f64) -> Vec<Polyline> {
    match shape {
        Outline::Contour => {
            let grown = boolean::offset_round(area, FillRule::EvenOdd, margin_mm);
            // Closing (grow, then shrink back) rounds the concave corners.
            let grown = boolean::offset_round(&grown, FillRule::EvenOdd, CORNER_MM);
            let closed = boolean::offset_round(&grown, FillRule::EvenOdd, -CORNER_MM);
            let outers: Vec<Polyline> = boolean::parts(&closed, FillRule::EvenOdd)
                .into_iter()
                .filter_map(|p| p.into_iter().next())
                .collect();
            // Filling the holes can leave whole islands nested inside a
            // filled ring. Merge them before drawing the cut line.
            let filled = boolean::normalize(&outers, FillRule::NonZero);
            boolean::simplify_rings(&filled, 0.05)
        }
        Outline::Rectangle => rounded_box(bounds, margin_mm).into_iter().collect(),
    }
}

/// `bounds` grown by `margin`, corners rounded to [`CORNER_MM`], but never
/// more than the margin (a rounder corner would come inside it: square at
/// none) nor than a small box takes, with a point every 0.2 mm along the
/// arcs. `None` for empty bounds.
fn rounded_box(bounds: Bounds, margin: f64) -> Option<Polyline> {
    if bounds.is_empty() {
        return None;
    }
    // A straight run (or a single stitch) still has a physical width.
    // Give a collapsed box room for the thread and its round end caps.
    let margin = if bounds.width().min(bounds.height()) <= 1e-9 {
        margin.max(LINE_MM / 2.0)
    } else {
        margin
    };
    let pad = P::new(margin, margin);
    let (lo, hi) = (bounds.min - pad, bounds.max + pad);
    let r = CORNER_MM.min(margin).min((hi.x - lo.x) / 2.0).min((hi.y - lo.y) / 2.0);
    if r <= 1e-9 {
        return Some(vec![lo, P::new(hi.x, lo.y), hi, P::new(lo.x, hi.y)]);
    }
    let steps = ((std::f64::consts::FRAC_PI_2 * r / 0.2).ceil() as usize).max(1);
    let mut ring = Polyline::new();
    // Each corner's arc, from the angle where the previous side ends.
    for (c, from) in [
        (P::new(hi.x - r, lo.y + r), -90.0f64),
        (P::new(hi.x - r, hi.y - r), 0.0),
        (P::new(lo.x + r, hi.y - r), 90.0),
        (P::new(lo.x + r, lo.y + r), 180.0),
    ] {
        for i in 0..=steps {
            let a = (from + 90.0 * i as f64 / steps as f64).to_radians();
            ring.push(c + P::new(a.cos(), a.sin()) * r);
        }
    }
    Some(ring)
}

/// Paper the template is printed on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    /// Width and height in portrait (mm).
    pub fn size_mm(self) -> (f64, f64) {
        match self {
            Paper::A4 => (210.0, 297.0),
            Paper::Letter => (215.9, 279.4),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Paper::A4 => "A4",
            Paper::Letter => "Letter",
        }
    }
}

/// Header and footer come ready from the caller: the studio passes translated
/// texts, the agent passes English ones (see [`default_labels`]).
#[derive(Clone, Debug)]
pub struct TemplateOptions {
    pub shape: Outline,
    pub margin_mm: f64,
    pub paper: Paper,
    /// The stitches in their threads' colours; otherwise a grey silhouette,
    /// for a black-and-white printer.
    pub colors: bool,
    pub header: String,
    pub footer: String,
}

/// The English header and footer.
pub fn default_labels(title: &str, bounds: Bounds, shape: Outline, margin_mm: f64) -> (String, String) {
    let shape = match shape {
        Outline::Contour => "contour",
        Outline::Rectangle => "rectangle",
    };
    (
        format!(
            "{title} \u{b7} {} \u{d7} {} mm \u{b7} margin {margin_mm} mm \u{b7} {shape}",
            bounds.width().round() as i64,
            bounds.height().round() as i64
        ),
        "Print at actual size (100%). Check the scale on the rulers.".to_string(),
    )
}

#[derive(Debug, PartialEq)]
pub enum SheetError {
    Empty,
    MarginOutOfRange,
    /// Largest margin that leaves room for a ruler, in the UI's 0.1 mm steps.
    ReduceMargin { paper: Paper, tenths: u8 },
    /// `fits` is the other paper, when the design fits on that one.
    DoesNotFit { paper: Paper, fits: Option<Paper> },
}

impl std::fmt::Display for SheetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SheetError::Empty => write!(f, "nothing to print: the design has no stitches"),
            SheetError::MarginOutOfRange => write!(f, "margin_mm must be between 0 and {MARGIN_MAX_MM}"),
            SheetError::ReduceMargin { paper, tenths } => write!(
                f,
                "to fit on {} with a ruler, reduce the margin to {} mm or less",
                paper.name(),
                f64::from(*tenths) / 10.0
            ),
            SheetError::DoesNotFit { paper, fits: Some(p) } => {
                write!(f, "doesn't fit on {}, use {}", paper.name(), p.name())
            }
            SheetError::DoesNotFit { paper, fits: None } => {
                write!(f, "doesn't fit on {} with the required ruler", paper.name())
            }
        }
    }
}

impl std::error::Error for SheetError {}

/// Printer-safe border of the paper (mm).
const PAPER_MARGIN_MM: f64 = 10.0;
/// Room kept above and below the block for the header and the footer (mm).
const BAND_MM: f64 = 8.0;
const TEXT_PT: f64 = 9.0;
const RULER_PT: f64 = 7.0;
/// How far the cross arms reach past the line, and the rulers sit from it:
/// beyond the arrow tips, clear of them (mm).
const ARM_MM: f64 = 8.0;
const RULER_GAP_MM: f64 = ARM_MM + 2.0;
const PT_MM: f64 = 25.4 / 72.0;
const BLACK: [u8; 3] = [0, 0, 0];
/// The silhouette in black and white.
const SILHOUETTE: [u8; 3] = [217, 217, 217];

fn line(pts: Vec<P>, closed: bool, width_mm: f64) -> Mark {
    Mark::Line { pts, closed, width_mm, rgb: BLACK, dash_mm: None }
}

fn ruler_label(at: P, v: f64, align: Align) -> Mark {
    Mark::Text { at, size_pt: RULER_PT, align, text: format!("{} mm", v.round() as i64) }
}

/// The stitches (coloured `lines`, or the grey `area`), the line, the cross
/// and the chosen rulers, in design mm. The cross is at the hoop's centre
/// (the origin), wherever in the hoop the design sits: it's lined up with
/// the hoop's own centre marks.
fn body(st: &Stitches, rings: &[Polyline], colors: bool, margin: f64, h_ruler: bool, v_ruler: bool) -> Vec<Mark> {
    let bounds = st.bounds;
    let c = P::new(0.0, 0.0);
    // The drawing's box, the cross in it: the arms and rulers go round both.
    let mut drawn = Bounds { min: bounds.min - P::new(margin, margin), max: bounds.max + P::new(margin, margin) };
    drawn.add(c);
    let (lo, hi) = (drawn.min, drawn.max);
    let mut marks = if colors {
        st.lines
            .iter()
            .map(|(rgb, pts)| Mark::Line { pts: pts.clone(), closed: false, width_mm: LINE_MM, rgb: *rgb, dash_mm: None })
            .collect()
    } else {
        vec![Mark::Fill { rings: st.area.clone(), rgb: SILHOUETTE }]
    };
    marks.extend(rings.iter().map(|r| line(r.clone(), true, 0.3)));
    // The cross, with an arrow at each tip.
    for (a, b) in [
        (P::new(lo.x - ARM_MM, c.y), P::new(hi.x + ARM_MM, c.y)),
        (P::new(c.x, lo.y - ARM_MM), P::new(c.x, hi.y + ARM_MM)),
    ] {
        marks.push(line(vec![a, b], false, 0.2));
        let u = (b - a) * (1.0 / (b - a).len());
        let n = P::new(-u.y, u.x);
        for (tip, dir) in [(a, u * -1.0), (b, u)] {
            let base = tip - dir * 2.5;
            marks.push(Mark::Fill { rings: vec![vec![tip, base + n, base - n]], rgb: BLACK });
        }
    }
    if h_ruler {
        let y = lo.y - RULER_GAP_MM;
        marks.push(line(vec![P::new(bounds.min.x, y), P::new(bounds.max.x, y)], false, 0.2));
        let w = bounds.width();
        for i in 0..=(w + 1e-9).floor() as usize {
            let x = bounds.min.x + i as f64;
            marks.push(line(vec![P::new(x, y), P::new(x, y - if i % 10 == 0 { 3.0 } else { 1.5 })], false, 0.1));
        }
        marks.push(line(vec![P::new(bounds.max.x, y), P::new(bounds.max.x, y - 3.0)], false, 0.1));
        marks.push(ruler_label(P::new(bounds.max.x, y - 4.0), w, Align::Right));
    }
    if v_ruler {
        let x = lo.x - RULER_GAP_MM;
        marks.push(line(vec![P::new(x, bounds.min.y), P::new(x, bounds.max.y)], false, 0.2));
        let h = bounds.height();
        for i in 0..=(h + 1e-9).floor() as usize {
            let y = bounds.min.y + i as f64;
            marks.push(line(vec![P::new(x, y), P::new(x - if i % 10 == 0 { 3.0 } else { 1.5 }, y)], false, 0.1));
        }
        marks.push(line(vec![P::new(x, bounds.max.y), P::new(x - 3.0, bounds.max.y)], false, 0.1));
        marks.push(ruler_label(P::new(x - 4.0, bounds.max.y + 0.9), h, Align::Right));
    }
    marks
}

/// The box round every mark (text sized by its cap height and descender).
fn extent(marks: &[Mark]) -> Bounds {
    let mut b = Bounds::empty();
    for m in marks {
        match m {
            Mark::Line { pts, .. } => pts.iter().for_each(|&p| b.add(p)),
            Mark::Fill { rings, .. } => rings.iter().flatten().for_each(|&p| b.add(p)),
            Mark::Text { at, size_pt, align, text } => {
                let (w, s) = (pdf::text_width_mm(text, *size_pt), size_pt * PT_MM);
                let x = pdf::text_left_mm(*at, *size_pt, align, text);
                b.add(P::new(x, at.y - 0.75 * s));
                b.add(P::new(x + w, at.y + 0.25 * s));
            }
        }
    }
    b
}

fn shift(m: &mut Mark, d: P) {
    match m {
        Mark::Line { pts, .. } => pts.iter_mut().for_each(|p| *p = *p + d),
        Mark::Fill { rings, .. } => rings.iter_mut().flatten().for_each(|p| *p = *p + d),
        Mark::Text { at, .. } => *at = *at + d,
    }
}

/// A header or footer line, centred, shrunk if it is wider than the page.
fn caption(text: &str, x: f64, y: f64, room: f64) -> Mark {
    let size_pt = TEXT_PT.min(TEXT_PT * room / pdf::text_width_mm(text, TEXT_PT));
    Mark::Text { at: P::new(x, y), size_pt, align: Align::Center, text: text.to_string() }
}

/// The page on `paper`, turned or not, and the room the block has on it
/// (inside the paper's border, between the header and the footer):
/// `(width, height, room across, room down)`.
fn room(paper: Paper, landscape: bool) -> (f64, f64, f64, f64) {
    let (pw, ph) = paper.size_mm();
    let (w, h) = if landscape { (ph, pw) } else { (pw, ph) };
    (w, h, w - 2.0 * PAPER_MARGIN_MM, h - 2.0 * (PAPER_MARGIN_MM + BAND_MM))
}

/// The page for `paper`, or `None` when the block does not fit it. A ruler is
/// left out on the side that is too tight, but never both: one stays to check
/// the scale by.
fn on_paper(st: &Stitches, rings: &[Polyline], o: &TemplateOptions, paper: Paper, landscape: bool) -> Option<Sheet> {
    let (w, h, uw, uh) = room(paper, landscape);
    let build = |hr, vr| {
        let marks = body(st, rings, o.colors, o.margin_mm, hr, vr);
        (extent(&marks), marks)
    };
    let (full, _) = build(true, true);
    let (hr, vr) = (full.height() <= uh + 1e-9, full.width() <= uw + 1e-9);
    if !hr && !vr {
        return None;
    }
    let (e, mut marks) = build(hr, vr);
    if e.width() > uw + 1e-9 || e.height() > uh + 1e-9 {
        return None;
    }
    let d = P::new(w / 2.0, h / 2.0) - e.center();
    marks.iter_mut().for_each(|m| shift(m, d));
    let (x, room) = (w / 2.0, w - 2.0 * PAPER_MARGIN_MM);
    if !o.header.trim().is_empty() {
        marks.push(caption(&o.header, x, PAPER_MARGIN_MM + 3.0, room));
    }
    if !o.footer.trim().is_empty() {
        marks.push(caption(&o.footer, x, h - PAPER_MARGIN_MM - 0.8, room));
    }
    Some(Sheet { width_mm: w, height_mm: h, marks })
}

/// What the sheet is drawn from, in mm, worked out once per design (the
/// window keeps it; the export works it out on the spot).
#[derive(Clone, Debug)]
pub struct Stitches {
    pub area: Vec<Polyline>,
    pub lines: Vec<([u8; 3], Polyline)>,
    pub bounds: Bounds,
}

impl Default for Stitches {
    fn default() -> Self {
        Stitches { area: Vec::new(), lines: Vec::new(), bounds: Bounds::empty() }
    }
}

impl Stitches {
    pub fn of(d: &Design) -> Self {
        Stitches { area: stitch_area(d), lines: stitch_lines(d), bounds: stitch_bounds(d) }
    }
}

pub fn sheet(st: &Stitches, o: &TemplateOptions) -> Result<Sheet, SheetError> {
    if !(0.0..=MARGIN_MAX_MM).contains(&o.margin_mm) {
        return Err(SheetError::MarginOutOfRange);
    }
    let (area, bounds) = (&st.area, st.bounds);
    if bounds.is_empty() || area.is_empty() {
        return Err(SheetError::Empty);
    }
    let rings = outline(area, bounds, o.shape, o.margin_mm);
    // Upright unless the whole block doesn't fit so; then turned if it's
    // wider than tall. Then a ruler goes; and before it's said not to fit,
    // the other way round, a ruler gone too.
    let full = extent(&body(st, &rings, o.colors, o.margin_mm, true, true));
    let on = |p: Paper| {
        let (_, _, uw, uh) = room(p, false);
        let upright = full.width() <= uw + 1e-9 && full.height() <= uh + 1e-9;
        let turn = !upright && full.width() > full.height();
        on_paper(st, &rings, o, p, turn).or_else(|| on_paper(st, &rings, o, p, !turn))
    };
    on(o.paper).ok_or_else(|| {
        let other = if o.paper == Paper::A4 { Paper::Letter } else { Paper::A4 };
        if on(other).is_some() {
            return SheetError::DoesNotFit { paper: o.paper, fits: Some(other) };
        }
        // Arrow tips extend beyond the stitches and outline. Measure the
        // cross and rulers alone to avoid offsetting every stitch on each
        // trial. The current margin already failed, so search below it.
        let frame = Stitches { bounds, ..Default::default() };
        let mut trial = o.clone();
        let (mut lo, mut hi) = (0, (o.margin_mm * 10.0).ceil() as u8);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            trial.margin_mm = f64::from(mid) / 10.0;
            if [false, true].into_iter().any(|turn| on_paper(&frame, &[], &trial, o.paper, turn).is_some()) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        match lo.checked_sub(1) {
            Some(tenths) => SheetError::ReduceMargin { paper: o.paper, tenths },
            None => SheetError::DoesNotFit { paper: o.paper, fits: None },
        }
    })
}

/// For callers that do not keep the [`Stitches`]: the sheet, then the PDF.
pub fn pdf(d: &Design, o: &TemplateOptions) -> Result<Vec<u8>, SheetError> {
    Ok(pdf::write(&sheet(&Stitches::of(d), o)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Block, Run};

    /// Runs given in mm (the `Design` holds tenths of a mm).
    fn design(runs: Vec<Vec<(f64, f64)>>) -> Design {
        Design {
            blocks: vec![Block {
                color: [0, 0, 0],
                runs: runs
                    .into_iter()
                    .map(|r| Run {
                        pts: r.into_iter().map(|(x, y)| P::new(x * 10.0, y * 10.0)).collect(),
                        trim_before: false,
                    })
                    .collect(),
            }],
            ..Design::default()
        }
    }

    /// Two runs at a right angle: an L, arms 30 mm along +x and +y.
    fn l_shape() -> Design {
        design(vec![
            vec![(0.0, 0.0), (30.0, 0.0)],
            vec![(0.0, 0.0), (0.0, 30.0)],
        ])
    }

    fn contour(d: &Design, margin: f64) -> Vec<Polyline> {
        outline(&stitch_area(d), stitch_bounds(d), Outline::Contour, margin)
    }

    fn inside(rings: &[Polyline], p: P) -> bool {
        let mut hit = false;
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
                {
                    hit = !hit;
                }
            }
        }
        hit
    }

    fn dist_to_line(rings: &[Polyline], p: P) -> f64 {
        let mut best = f64::MAX;
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let ab = b - a;
                let t = (((p - a).x * ab.x + (p - a).y * ab.y)
                    / (ab.x * ab.x + ab.y * ab.y).max(1e-12))
                .clamp(0.0, 1.0);
                best = best.min((p - (a + ab * t)).len());
            }
        }
        best
    }

    fn bbox(rings: &[Polyline]) -> Bounds {
        let mut b = Bounds::empty();
        for p in rings.iter().flatten() {
            b.add(*p);
        }
        b
    }

    #[test]
    fn contour_keeps_the_margin_from_every_stitch() {
        let d = l_shape();
        let c = contour(&d, 2.0);
        assert_eq!(c.len(), 1);
        for p in d.blocks[0].runs.iter().flat_map(|r| &r.pts).map(|&p| p * 0.1) {
            assert!(inside(&c, p));
            assert!(dist_to_line(&c, p) >= 2.0 - 0.05, "{p:?}");
        }
        // Along the runs too, not only at their ends.
        for t in 0..=30 {
            for p in [P::new(t as f64, 0.0), P::new(0.0, t as f64)] {
                assert!(inside(&c, p) && dist_to_line(&c, p) >= 2.0 - 0.05, "{p:?}");
            }
        }
    }

    #[test]
    fn a_lone_stitch_and_a_thin_run_are_inside() {
        for d in [
            design(vec![vec![(5.0, 5.0)]]),
            design(vec![vec![(0.0, 0.0), (30.0, 0.0)]]),
        ] {
            let c = contour(&d, 1.0);
            assert_eq!(c.len(), 1);
            for p in d.blocks[0].runs.iter().flat_map(|r| &r.pts).map(|&p| p * 0.1) {
                assert!(inside(&c, p));
                assert!(dist_to_line(&c, p) >= 1.0 - 0.05);
            }
        }
    }

    /// The rectangle's corners never come inside the margin: rounded to
    /// the margin at most, square at none.
    #[test]
    fn rectangle_corners_keep_the_margin() {
        let d = design(vec![vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 0.0)]]);
        let b = stitch_bounds(&d);
        for m in [0.0, 1.0, 2.0, 3.0] {
            let r = outline(&stitch_area(&d), b, Outline::Rectangle, m);
            assert_eq!(r.len(), 1, "margin {m}");
            for c in [b.min, P::new(b.max.x, b.min.y), b.max, P::new(b.min.x, b.max.y)] {
                let gap = dist_to_line(&r, c);
                assert!(inside(&r, c) || gap < 0.01, "margin {m}: {c:?} outside");
                assert!(gap >= m - 0.01, "margin {m}: {c:?} only {gap} from the line");
            }
        }
    }

    /// Parts near enough for the margin to join are one line; far apart, one each.
    #[test]
    fn near_parts_merge_and_far_ones_do_not() {
        let far = design(vec![vec![(0.0, 0.0), (10.0, 0.0)], vec![(0.0, 30.0), (10.0, 30.0)]]);
        assert_eq!(contour(&far, 2.0).len(), 2);
        let near = design(vec![vec![(0.0, 0.0), (10.0, 0.0)], vec![(0.0, 5.0), (10.0, 5.0)]]);
        assert_eq!(contour(&near, 2.0).len(), 1);
    }

    #[test]
    fn holes_are_dropped() {
        let d = design(vec![vec![
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 40.0),
            (0.0, 40.0),
            (0.0, 0.0),
        ]]);
        let c = contour(&d, 2.0);
        assert_eq!(c.len(), 1);
        assert!(inside(&c, P::new(20.0, 20.0)));
    }

    #[test]
    fn stitches_inside_a_closed_border_leave_no_inner_cut_line() {
        let d = design(vec![
            vec![(0.0, 0.0), (60.0, 0.0), (60.0, 60.0), (0.0, 60.0), (0.0, 0.0)],
            vec![(25.0, 25.0), (35.0, 35.0)],
        ]);
        let rings = contour(&d, 2.0);
        assert_eq!(rings.len(), 1);
        assert!(inside(&rings, P::new(30.0, 30.0)));
    }

    #[test]
    fn rectangle_is_bounds_plus_margin_with_round_corners() {
        let d = design(vec![vec![(0.0, 0.0), (40.0, 0.0), (40.0, 20.0)]]);
        let b = stitch_bounds(&d);
        let r = outline(&stitch_area(&d), b, Outline::Rectangle, 3.0);
        assert_eq!(r.len(), 1);
        let bb = bbox(&r);
        assert!(
            (bb.min.x - (b.min.x - 3.0)).abs() < 0.01 && (bb.min.y - (b.min.y - 3.0)).abs() < 0.01
        );
        assert!(
            (bb.max.x - (b.max.x + 3.0)).abs() < 0.01 && (bb.max.y - (b.max.y + 3.0)).abs() < 0.01
        );
        let corner = P::new(b.max.x + 3.0, b.max.y + 3.0);
        assert!(!inside(&r, corner));
        let gap = dist_to_line(&r, corner);
        assert!((gap - 2.0 * (2f64.sqrt() - 1.0)).abs() < 0.05, "{gap}");
    }

    #[test]
    fn concave_corners_are_rounded() {
        let c = contour(&l_shape(), 2.0);
        // The contour's own inner corner is at (2.2, 2.2) (margin plus the
        // half-width of the stitch line); rounding fills in around it.
        let v = 2.2 + 0.5 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(inside(&c, P::new(v, v)));
        // ...and not past the arc.
        assert!(!inside(&c, P::new(2.2 + 0.9, 2.2 + 0.9)));
    }

    #[test]
    fn margin_zero_hugs_the_stitches() {
        let d = l_shape();
        let b = stitch_bounds(&d);
        for shape in [Outline::Contour, Outline::Rectangle] {
            let o = outline(&stitch_area(&d), b, shape, 0.0);
            assert!(!o.is_empty() && o.iter().all(|r| r.len() >= 3), "{shape:?}");
            let bb = bbox(&o);
            for (a, e) in [
                (bb.min.x, b.min.x),
                (bb.min.y, b.min.y),
                (bb.max.x, b.max.x),
                (bb.max.y, b.max.y),
            ] {
                assert!((a - e).abs() <= 0.3, "{shape:?}: {a} vs {e}");
            }
        }
    }

    // ---- the sheet ----

    use crate::formats::pdf::{Align, Mark, Sheet};

    /// A rectangle of runs: `w` x `h` mm with its corner at (x, y).
    fn boxed(x: f64, y: f64, w: f64, h: f64) -> Design {
        design(vec![vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]])
    }

    fn opts(paper: Paper, shape: Outline) -> TemplateOptions {
        TemplateOptions {
            shape,
            margin_mm: 2.0,
            paper,
            colors: false,
            header: "Head".into(),
            footer: "Foot".into(),
        }
    }

    fn make(d: &Design, o: &TemplateOptions) -> Result<Sheet, SheetError> {
        sheet(&Stitches::of(d), o)
    }

    fn lines(s: &Sheet) -> Vec<(&Vec<P>, f64)> {
        s.marks
            .iter()
            .filter_map(|m| match m {
                Mark::Line { pts, width_mm, .. } => Some((pts, *width_mm)),
                _ => None,
            })
            .collect()
    }

    fn texts(s: &Sheet) -> Vec<(P, f64, &Align, &str)> {
        s.marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text { at, size_pt, align, text } => Some((*at, *size_pt, align, text.as_str())),
                _ => None,
            })
            .collect()
    }

    /// The box round the drawing (everything but the texts).
    fn drawn(s: &Sheet) -> Bounds {
        let mut b = Bounds::empty();
        for m in &s.marks {
            match m {
                Mark::Line { pts, .. } => pts.iter().for_each(|&p| b.add(p)),
                Mark::Fill { rings, .. } => rings.iter().flatten().for_each(|&p| b.add(p)),
                Mark::Text { .. } => {}
            }
        }
        b
    }

    fn inside_margin(s: &Sheet) {
        let ok = |x: f64, y: f64| {
            x >= 10.0 - 1e-6 && x <= s.width_mm - 10.0 + 1e-6 && y >= 10.0 - 1e-6 && y <= s.height_mm - 10.0 + 1e-6
        };
        for m in &s.marks {
            match m {
                Mark::Line { pts, .. } => assert!(pts.iter().all(|p| ok(p.x, p.y)), "{pts:?}"),
                Mark::Fill { rings, .. } => assert!(rings.iter().flatten().all(|p| ok(p.x, p.y))),
                Mark::Text { at, size_pt, align, text } => {
                    let w = crate::formats::pdf::text_width_mm(text, *size_pt);
                    let x0 = crate::formats::pdf::text_left_mm(*at, *size_pt, align, text);
                    assert!(ok(x0, at.y) && ok(x0 + w, at.y), "{text}");
                }
            }
        }
    }

    #[test]
    fn cross_is_at_the_hoops_center() {
        // In the middle of the hoop, off to one side, and clear of its centre.
        for (x, y) in [(-44.0, -31.0), (-30.0, -50.0), (15.0, 20.0)] {
            let d = boxed(x, y, 88.0, 62.0);
            cross_at_origin(&d);
        }
    }

    fn cross_at_origin(d: &Design) {
        let area = stitch_area(d);
        let s = make(d, &opts(Paper::A4, Outline::Contour)).unwrap();
        // Where the area went: the silhouette is the area moved.
        let sil = s
            .marks
            .iter()
            .find_map(|m| match m {
                Mark::Fill { rings, rgb } if *rgb == SILHOUETTE => Some(rings),
                _ => None,
            })
            .unwrap();
        let (a, b) = (bbox(&area), bbox(sil));
        let at = b.min - a.min;
        let cross: Vec<_> = lines(&s).into_iter().filter(|(p, w)| p.len() == 2 && *w == 0.2).collect();
        let h = cross.iter().find(|(p, _)| p[0].y == p[1].y && (p[0].y - at.y).abs() < 1e-6).unwrap().0;
        let v = cross.iter().find(|(p, _)| p[0].x == p[1].x && (p[0].x - at.x).abs() < 1e-6).unwrap().0;
        // Both lines run past the line, 5 mm at least.
        let ring = bbox(
            &s.marks
                .iter()
                .filter_map(|m| match m {
                    Mark::Line { pts, closed: true, .. } => Some(pts.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
        );
        assert!(h[0].x.min(h[1].x) <= ring.min.x - 5.0 && h[0].x.max(h[1].x) >= ring.max.x + 5.0);
        assert!(v[0].y.min(v[1].y) <= ring.min.y - 5.0 && v[0].y.max(v[1].y) >= ring.max.y + 5.0);
    }

    /// A design's units are tenths of a mm: 880 × 620 of them is 88 × 62 mm.
    #[test]
    fn design_units_are_tenths_of_a_mm() {
        let pts = [(0.0, 0.0), (880.0, 0.0), (880.0, 620.0), (0.0, 620.0), (0.0, 0.0)];
        let d = Design {
            blocks: vec![Block {
                color: [0, 0, 0],
                runs: vec![Run { pts: pts.iter().map(|&(x, y)| P::new(x, y)).collect(), trim_before: false }],
            }],
            ..Design::default()
        };
        let s = make(&d, &opts(Paper::A4, Outline::Contour)).expect("fits on A4");
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"88 mm") && t.contains(&"62 mm"), "{t:?}");
        assert!(pdf(&d, &opts(Paper::A4, Outline::Contour)).is_ok());
    }

    #[test]
    fn rulers_have_the_rounded_size() {
        let d = boxed(0.0, 0.0, 87.9, 61.6);
        let s = make(&d, &opts(Paper::A4, Outline::Rectangle)).unwrap();
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"88 mm") && t.contains(&"62 mm"), "{t:?}");
        // The longest horizontal line above the drawing is the ruler.
        let sil_top = s
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Line { pts, closed: true, .. } => Some(bbox(std::slice::from_ref(pts)).min.y),
                _ => None,
            })
            .fold(f64::MAX, f64::min);
        let ruler = lines(&s)
            .into_iter()
            .filter(|(p, _)| p.len() == 2 && p[0].y == p[1].y && p[0].y < sil_top)
            .map(|(p, _)| (p[1].x - p[0].x).abs())
            .fold(0.0, f64::max);
        assert!((ruler - 87.9).abs() < 0.01, "{ruler}");
    }

    #[test]
    fn header_and_footer_are_placed() {
        let d = boxed(0.0, 0.0, 60.0, 40.0);
        let o = opts(Paper::A4, Outline::Rectangle);
        let s = make(&d, &o).unwrap();
        let t = texts(&s);
        let head = t.iter().find(|t| t.3 == "Head").unwrap().0;
        let foot = t.iter().find(|t| t.3 == "Foot").unwrap().0;
        let block = drawn(&s);
        assert!(head.y >= 10.0 && head.y < block.min.y, "{head:?} {block:?}");
        assert!(foot.y <= s.height_mm - 10.0 && foot.y > block.max.y, "{foot:?} {block:?}");
        inside_margin(&s);
        let b = Bounds { min: P::new(0.0, 0.0), max: P::new(87.9, 61.6) };
        assert_eq!(
            default_labels("Rose", b, Outline::Contour, 2.0),
            (
                "Rose \u{b7} 88 \u{d7} 62 mm \u{b7} margin 2 mm \u{b7} contour".to_string(),
                "Print at actual size (100%). Check the scale on the rulers.".to_string()
            )
        );
    }

    #[test]
    fn wide_design_turns_the_page() {
        let s = make(&boxed(0.0, 0.0, 250.0, 60.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        assert_eq!((s.width_mm, s.height_mm), (297.0, 210.0));
        inside_margin(&s);
        let s = make(&boxed(0.0, 0.0, 60.0, 80.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        assert_eq!((s.width_mm, s.height_mm), (210.0, 297.0));
    }

    /// A design that fits upright stays upright, however wide its block.
    #[test]
    fn near_square_design_stays_portrait() {
        for shape in [Outline::Contour, Outline::Rectangle] {
            let s = make(&boxed(0.0, 0.0, 46.0, 45.0), &opts(Paper::A4, shape)).unwrap();
            assert_eq!((s.width_mm, s.height_mm), (210.0, 297.0), "{shape:?}");
        }
    }

    /// The cross's arrowheads are clear of both rulers.
    #[test]
    fn arrow_tips_keep_off_the_rulers() {
        for (w, h) in [(88.0, 62.0), (46.0, 45.0), (20.0, 120.0)] {
            let s = make(&boxed(0.0, 0.0, w, h), &opts(Paper::A4, Outline::Rectangle)).unwrap();
            let boxed_in = |pts: &[P]| {
                let mut b = Bounds::empty();
                pts.iter().for_each(|&p| b.add(p));
                b
            };
            // Each ruler's band: its ticks (and so its line, where they start).
            let (mut across, mut down) = (Bounds::empty(), Bounds::empty());
            for (pts, width) in lines(&s) {
                if width == 0.1 {
                    let band = if pts[0].x == pts[1].x { &mut across } else { &mut down };
                    pts.iter().for_each(|&p| band.add(p));
                }
            }
            assert!(!across.is_empty() && !down.is_empty(), "{w}x{h}: both rulers");
            let arrows: Vec<Bounds> = s
                .marks
                .iter()
                .filter_map(|m| match m {
                    Mark::Fill { rings, rgb } if *rgb == BLACK => Some(boxed_in(&rings[0])),
                    _ => None,
                })
                .collect();
            assert_eq!(arrows.len(), 4);
            let meets = |a: &Bounds, b: &Bounds| {
                a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
            };
            for a in &arrows {
                assert!(!meets(a, &across) && !meets(a, &down), "{w}x{h}: {a:?} on a ruler");
            }
        }
    }

    #[test]
    fn tight_side_loses_its_ruler() {
        // 165 mm wide: fits A4 portrait only without the vertical ruler.
        let s = make(&boxed(0.0, 0.0, 165.0, 200.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"165 mm") && !t.contains(&"200 mm"), "{t:?}");
        inside_margin(&s);
        // Room to spare: both rulers.
        let s = make(&boxed(0.0, 0.0, 100.0, 120.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"100 mm") && t.contains(&"120 mm"));
    }

    /// Too tall to fit upright with both rulers: still upright (taller than
    /// wide), the top ruler goes; taller still, it doesn't fit.
    #[test]
    fn tall_design_stays_upright_and_loses_its_top_ruler() {
        let s = make(&boxed(0.0, 0.0, 100.0, 235.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        assert_eq!((s.width_mm, s.height_mm), (210.0, 297.0));
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"235 mm") && !t.contains(&"100 mm"), "{t:?}");
        inside_margin(&s);
        assert_eq!(
            make(&boxed(0.0, 0.0, 100.0, 290.0), &opts(Paper::A4, Outline::Rectangle)).err(),
            Some(SheetError::DoesNotFit { paper: Paper::A4, fits: None })
        );
    }

    /// Wider than tall but too tall to turn: upright without the left ruler.
    #[test]
    fn upright_without_a_ruler_beats_refusing() {
        for (w, h) in [(165.0, 160.0), (170.0, 160.0), (160.0, 158.0)] {
            let s = make(&boxed(0.0, 0.0, w, h), &opts(Paper::A4, Outline::Rectangle))
                .unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
            assert_eq!((s.width_mm, s.height_mm), (210.0, 297.0), "{w}x{h}");
            inside_margin(&s);
        }
        let s = make(&boxed(0.0, 0.0, 165.0, 160.0), &opts(Paper::A4, Outline::Rectangle)).unwrap();
        let t: Vec<_> = texts(&s).into_iter().map(|t| t.3).collect();
        assert!(t.contains(&"165 mm") && !t.contains(&"160 mm"), "{t:?}");
    }

    /// One ruler at least stays, to check the scale by: needing both gone
    /// is not fitting.
    #[test]
    fn never_both_rulers_dropped() {
        let d = boxed(0.0, 0.0, 165.0, 235.0);
        let mut o = opts(Paper::A4, Outline::Rectangle);
        let Err(SheetError::ReduceMargin { paper: Paper::A4, tenths }) = make(&d, &o) else {
            panic!("expected a smaller margin to be suggested");
        };
        o.margin_mm = f64::from(tenths) / 10.0;
        let s = make(&d, &o).unwrap();
        inside_margin(&s);
        assert!(texts(&s).iter().any(|t| matches!(t.3, "165 mm" | "235 mm")));
        o.margin_mm += 0.1;
        assert!(make(&d, &o).is_err());
    }

    #[test]
    fn too_big_says_which_paper() {
        let a4 = opts(Paper::A4, Outline::Rectangle);
        assert_eq!(
            make(&boxed(0.0, 0.0, 200.0, 280.0), &a4).err(),
            Some(SheetError::DoesNotFit { paper: Paper::A4, fits: None })
        );
        // Wide enough for Letter's width only without the ruler, too wide for A4.
        assert_eq!(
            make(&boxed(0.0, 0.0, 175.0, 200.0), &a4).err(),
            Some(SheetError::DoesNotFit { paper: Paper::A4, fits: Some(Paper::Letter) })
        );
        let letter = opts(Paper::Letter, Outline::Rectangle);
        assert!(make(&boxed(0.0, 0.0, 175.0, 200.0), &letter).is_ok());
        let e = SheetError::DoesNotFit { paper: Paper::A4, fits: Some(Paper::Letter) };
        assert_eq!(e.to_string(), "doesn't fit on A4, use Letter");
        let e = SheetError::DoesNotFit { paper: Paper::A4, fits: None };
        assert_eq!(e.to_string(), "doesn't fit on A4 with the required ruler");
    }

    #[test]
    fn empty_design_is_refused() {
        let o = opts(Paper::A4, Outline::Contour);
        assert_eq!(sheet(&Stitches::default(), &o).err(), Some(SheetError::Empty));
        assert_eq!(pdf(&Design::default(), &o).err(), Some(SheetError::Empty));
        let d = boxed(0.0, 0.0, 20.0, 20.0);
        for m in [11.0, -1.0, f64::NAN] {
            let o = TemplateOptions { margin_mm: m, ..o.clone() };
            assert_eq!(make(&d, &o).err(), Some(SheetError::MarginOutOfRange));
        }
    }

    /// In colour, each run is drawn in its thread's colour and there's no
    /// grey silhouette; in black and white, the silhouette and only black.
    #[test]
    fn colors_draw_the_stitches_in_their_threads() {
        let mut d = boxed(0.0, 0.0, 40.0, 30.0);
        d.blocks[0].color = [200, 30, 60];
        let o = TemplateOptions { colors: true, ..opts(Paper::A4, Outline::Contour) };
        let s = make(&d, &o).unwrap();
        let colored = s
            .marks
            .iter()
            .filter(|m| matches!(m, Mark::Line { rgb: [200, 30, 60], .. }))
            .count();
        assert_eq!(colored, 1);
        assert!(!s.marks.iter().any(|m| matches!(m, Mark::Fill { rgb: SILHOUETTE, .. })));
        let s = make(&d, &opts(Paper::A4, Outline::Contour)).unwrap();
        assert!(s.marks.iter().any(|m| matches!(m, Mark::Fill { rgb: SILHOUETTE, .. })));
        assert!(s.marks.iter().all(|m| match m {
            Mark::Line { rgb, .. } | Mark::Fill { rgb, .. } => *rgb == BLACK || *rgb == SILHOUETTE,
            Mark::Text { .. } => true,
        }));
    }

    #[test]
    fn zero_margin_keeps_a_cut_line_and_empty_captions_are_omitted() {
        let mut o = opts(Paper::A4, Outline::Rectangle);
        o.margin_mm = 0.;
        o.header.clear();
        o.footer.clear();
        for end in [(240., 0.), (0., 171.), (0., 0.)] {
            let s = make(&design(vec![vec![(0., 0.), end]]), &o).unwrap();
            assert!(s.marks.iter().any(|m| matches!(m, Mark::Line { closed: true, pts, .. }
                if bbox(std::slice::from_ref(pts)).width() > 0. && bbox(std::slice::from_ref(pts)).height() > 0.)));
            assert!(texts(&s).iter().all(|t| !t.3.is_empty()));
            let pdf = String::from_utf8(pdf::write(&s)).unwrap();
            assert!(!pdf.contains("NaN") && !pdf.contains("inf"));
        }
    }

    #[test]
    fn a_lone_stitch_still_gets_a_sheet() {
        let d = design(vec![vec![(5.0, 5.0)]]);
        let s = make(&d, &opts(Paper::A4, Outline::Rectangle)).unwrap();
        inside_margin(&s);
        assert!(texts(&s).iter().any(|t| t.3 == "0 mm"));
        assert!(pdf(&d, &opts(Paper::A4, Outline::Rectangle)).unwrap().starts_with(b"%PDF"));
    }
}
