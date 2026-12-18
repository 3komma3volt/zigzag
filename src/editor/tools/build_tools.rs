//! What the build tools tool keeps between frames (moved from the studio's
//! `build_tools.rs`).

use crate::document::Face;
use crate::geom::P;
use std::sync::Arc;
use crate::editor::Editor;
use crate::editor::cursor::Glyph;
use crate::editor::icon::Icon;
use crate::editor::overlay::{Overlay, loop_line};
use crate::editor::workspace::Workspace;
use crate::i18n::tr;
use crate::{tr, trn};
use epaint::{Color32, Shape, Stroke};
use epaint::emath::{Pos2, Rect};
use crate::bezier::{self, SubPath};
use crate::boolean;
use crate::document::Erased;
use crate::geom::Polyline;
use crate::svg::Geometry;

/// The drags in hand, and the Blob Brush's options.
pub struct BuildTools {
    /// The drag so far (design units): the Knife's cut, the Blob Brush's
    /// line, the Shape Builder's way across the parts.
    pub samples: Vec<P>,
    /// Alt was down at the press: the Knife cuts straight, the Shape
    /// Builder takes away.
    pub alt: bool,
    /// The Blob Brush's size (mm across), and how much of the hand's
    /// wobble it takes out (0–100).
    pub blob_mm: f64,
    pub blob_smooth: f64,
    /// The Eraser's size (mm across).
    pub eraser_mm: f64,
    /// Each object's box, for the Scissors to pass by all that the pointer
    /// is nowhere near: found once for each revision.
    pub scissors_boxes: Option<(u64, Arc<Vec<crate::geom::Bounds>>)>,
    /// The Shape Builder's faces, as last found.
    pub faces: Option<FaceMap>,
    /// The Paint Bucket's options: gaps narrower than this are closed
    /// (mm), and how far the new fill runs under what's round it (mm).
    pub bucket_gap_mm: f64,
    pub bucket_overlap_mm: f64,
    /// The areas the Paint Bucket can fill.
    pub bucket: Bucket,
}

impl Default for BuildTools {
    fn default() -> Self {
        BuildTools {
            samples: Vec::new(),
            alt: false,
            blob_mm: 4.0,
            blob_smooth: BLOB_SMOOTH,
            eraser_mm: 3.0,
            scissors_boxes: None,
            faces: None,
            bucket_gap_mm: 0.5,
            bucket_overlap_mm: 0.3,
            bucket: Bucket::default(),
        }
    }
}

impl BuildTools {
    pub fn dragging(&self) -> bool {
        !self.samples.is_empty()
    }

    pub(crate) fn active(&self) -> bool {
        self.dragging() || self.bucket.clicked.is_some()
    }

    /// Let go of a drag or a pending fill. Dropping the search stops its
    /// worker, leaving the areas already found available for the next click.
    pub fn cancel(&mut self) {
        self.samples.clear();
        self.bucket.clicked = None;
        self.bucket.search = None;
    }
}

/// The Shape Builder's faces: the document revision and the selection
/// (each shape's uid and where it is in the sewing order, which changes
/// without a new revision) they were found for, the shapes they're of
/// (indices, back to front), and the faces.
pub type FaceMap = ((u64, Vec<(usize, usize)>), Arc<[usize]>, Arc<[Face]>);

/// What the Paint Bucket's areas are found for: the document's revision,
/// the gap closed (its bits), the objects it pours between (uids), and the
/// one it pours onto (see [`Document::bucket_ground`]).
type BucketKey = (u64, u64, Vec<usize>, Option<usize>);

/// Areas, each its outline, then its holes.
type Areas = Arc<[Vec<Polyline>]>;

/// The areas the Paint Bucket can fill. They're found away from the
/// window, which goes on meanwhile: a traced design can take seconds.
#[derive(Default)]
pub struct Bucket {
    /// Those found, for the last few grounds, the newest last.
    found: Vec<(BucketKey, Areas)>,
    /// Those being found.
    search: Option<BucketSearch>,
    /// Clicked before they were: where, and what for.
    clicked: Option<(BucketKey, P)>,
}

struct BucketSearch {
    key: BucketKey,
    done: std::sync::mpsc::Receiver<Vec<Vec<Polyline>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for BucketSearch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// How many grounds' areas are kept: going back and forth over a few
/// objects doesn't find them all again.
const GROUNDS_KEPT: usize = 8;

/// How long the window waits for a search: most are done by then, and
/// their area shows at once.
const BUCKET_WAIT: std::time::Duration = std::time::Duration::from_millis(6);

/// The Paint Bucket's gap and overlap, smallest and largest (mm).
pub const BUCKET_GAP_MM: std::ops::RangeInclusive<f64> = 0.0..=5.0;
pub const BUCKET_OVERLAP_MM: std::ops::RangeInclusive<f64> = 0.0..=2.0;

pub const BLUE: Color32 = Color32::from_rgb(40, 140, 255);
pub const RED: Color32 = Color32::from_rgb(255, 42, 42);

/// The Blob Brush's size, smallest and largest (mm), and what `[` and `]`
/// change it by.
pub const BLOB_MM: std::ops::RangeInclusive<f64> = 1.0..=40.0;
/// What the Blob Brush's smoothness starts as.
const BLOB_SMOOTH: f64 = 40.0;
pub const BLOB_STEP: f64 = 0.5;

/// A dashed line that shows on any fabric and any thread.
pub fn dashed(overlay: &mut Overlay, pts: &[Pos2], color: Color32) {
    if pts.len() < 2 {
        return;
    }
    overlay.add(Shape::line(
        pts.to_vec(),
        Stroke::new(3.0, Color32::from_white_alpha(170)),
    ));
    overlay.extend(Shape::dashed_line(
        pts,
        Stroke::new(1.5, color),
        5.0,
        3.0,
    ));
}

/// How far `p` is from the line `a`–`b`.
pub fn off_line(p: P, a: P, b: P) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.dist(a + ab * t)
}

/// Where a press at `q` would cut `path`, (subpath, segment start, t) and
/// the point itself: a point of it near enough, else its nearest segment.
/// An open line can't be cut at its end; where another subpath passes
/// there, that one is.
fn cut_place(path: &[SubPath], q: P, tol: f64) -> Option<((usize, usize, f64), P)> {
    let place = |path: &[SubPath]| {
        bezier::hit_anchor(path, q, tol)
            .map(|(s, k)| (s, k, 0.0))
            .or_else(|| bezier::hit_segment(path, q, tol))
    };
    let point = |(s, a, t): (usize, usize, f64)| {
        let sp = path.get(s)?;
        let n = sp.anchors.len();
        let k = if t <= 1e-6 {
            Some(a)
        } else if t >= 1.0 - 1e-6 {
            Some((a + 1) % n)
        } else {
            None
        };
        match k {
            Some(k) if !sp.closed && (k == 0 || k + 1 >= n) => None,
            Some(k) => Some(sp.anchors[k].p),
            None => Some(bezier::cubic_at(&sp.cubic(a, (a + 1) % n), t)),
        }
    };
    let first = place(path)?;
    if let Some(at) = point(first) {
        return Some((first, at));
    }
    (0..path.len()).filter(|&s| s != first.0).find_map(|s| {
        let (_, a, t) = place(&path[s..=s])?;
        Some(((s, a, t), point((s, a, t))?))
    })
}

/// A test for "within `r` of the line `line`", quick to say no far from
/// it: what the Eraser's band covers of a line.
pub fn near_line(line: Vec<P>, r: f64) -> impl Fn(P) -> bool {
    let mut b = crate::geom::Bounds::empty();
    line.iter().for_each(|&p| b.add(p));
    move |q: P| {
        q.x >= b.min.x - r
            && q.x <= b.max.x + r
            && q.y >= b.min.y - r
            && q.y <= b.max.y + r
            && match line.as_slice() {
                [] => false,
                [a] => a.dist(q) <= r,
                _ => line.windows(2).any(|w| off_line(q, w[0], w[1]) <= r),
            }
    }
}

/// Lines 45° across the inside of a shape (its rings on screen, even-odd),
/// `gap` apart: the hatching of a part the Shape Builder is over.
pub fn hatch(rings: &[Vec<Pos2>], gap: f32) -> Vec<[Pos2; 2]> {
    // In a frame turned 45°: u along the lines, v across them.
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let turn = |p: Pos2| (k * (p.x + p.y), k * (p.y - p.x));
    let back = |u: f32, v: f32| Pos2::new(k * (u - v), k * (u + v));
    let edges: Vec<((f32, f32), (f32, f32))> = rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (turn(r[i]), turn(r[(i + 1) % r.len()]))))
        .collect();
    let (lo, hi) = edges.iter().fold((f32::MAX, f32::MIN), |(lo, hi), (a, b)| {
        (lo.min(a.1).min(b.1), hi.max(a.1).max(b.1))
    });
    if edges.is_empty() || !gap.is_finite() || gap <= 0.0 || !(hi - lo).is_finite() {
        return Vec::new();
    }
    // (No more lines than can be told apart: a part filling the window.)
    let gap = gap.max((hi - lo) / 400.0);
    let mut out = Vec::new();
    let mut v = (lo / gap).ceil() * gap + gap * 0.5;
    while v < hi {
        let mut xs: Vec<f32> = edges
            .iter()
            .filter(|(a, b)| (a.1 > v) != (b.1 > v))
            .map(|(a, b)| a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1))
            .collect();
        xs.sort_by(f32::total_cmp);
        for pair in xs.chunks_exact(2) {
            out.push([back(pair[0], v), back(pair[1], v)]);
        }
        let next = v + gap;
        if !(next > v) {
            break;
        }
        v = next;
    }
    out
}

impl Workspace {
    /// The objects one of these tools may change: free, and inside the
    /// group that's been entered.
    pub fn workable(&self, ed: &Editor, i: usize) -> bool {
        ed.in_scope(i) && ed.free(i)
    }

    /// Start, grow and end the drag these tools share. Returns the drag
    /// when it's let go (a click: its one point), having taken it.
    pub fn build_drag(
        &mut self,
        input: &crate::editor::input::CanvasInput,
        rect: Rect,
        straight: bool,
    ) -> Option<Vec<P>> {
        self.build_drag_with(input, rect, straight, false)
    }

    fn build_drag_with(
        &mut self,
        input: &crate::editor::input::CanvasInput,
        rect: Rect,
        straight: bool,
        square_box: bool,
    ) -> Option<Vec<P>> {
        let px = self.view.scale as f64 / 10.0;
        let (alt, shift) = (input.mods.alt, input.mods.shift);
        if input.drag_started_by(crate::editor::input::Button::Primary)
            && let Some(at) = input.press_origin
        {
            self.view_tools.build.samples = vec![self.view.to_design(rect, at)];
            self.view_tools.build.alt = alt;
        }
        let held = input.dragged_by(crate::editor::input::Button::Primary);
        let b = &mut self.view_tools.build;
        if held
            && !b.samples.is_empty()
            && let Some(pos) = input.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            if straight && b.alt {
                // From the press straight to the pointer (45° steps for a
                // line, or a square when dragging an eraser box).
                let from = b.samples[0];
                b.samples.truncate(1);
                let end = if !shift {
                    q
                } else if square_box {
                    let d = q - from;
                    let side = d.x.abs().max(d.y.abs());
                    P::new(
                        from.x + side * if d.x < 0.0 { -1.0 } else { 1.0 },
                        from.y + side * if d.y < 0.0 { -1.0 } else { 1.0 },
                    )
                } else {
                    bezier::constrain_45(from, q)
                };
                b.samples.push(end);
            } else if b.samples.last().is_none_or(|l| l.dist(q) * px >= 1.0) {
                b.samples.push(q);
            }
            self.repaint = true;
        }
        if input.drag_stopped() {
            let drawn = std::mem::take(&mut b.samples);
            return (!drawn.is_empty()).then_some(drawn);
        }
        if input.clicked()
            && let Some(pos) = input.interact_pointer_pos()
        {
            b.samples.clear();
            b.alt = alt;
            return Some(vec![self.view.to_design(rect, pos)]);
        }
        if !held {
            // (Let go off the canvas, or the tool left mid-drag.)
            b.samples.clear();
        }
        None
    }

    /// Canvas input and drawing for the Knife.
    pub fn knife_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        self.want_cursor(Glyph::Cross(Some(Icon::Knife)));
        let px = self.view.scale as f64 / 10.0;
        let done = self.build_drag(input, rect, true);
        let line: Vec<Pos2> = self
            .view_tools
            .build
            .samples
            .iter()
            .map(|&p| self.view.to_screen(rect, p))
            .collect();
        dashed(overlay, &line, BLUE);
        if let Some(cut) = done {
            let length: f64 = cut.windows(2).map(|w| w[0].dist(w[1])).sum();
            if cut.len() >= 2 && length * px >= 2.0 {
                self.finish_knife(ed, &cut);
            }
        }
        self.hint(if ed.sel_indices().is_empty() {
                tr("Cut across a shape, open line or satin column · Alt for a straight cut (Shift: 45° steps)")
            } else {
                tr("Draw a cut right across the selected shapes · Alt for a straight cut (Shift: 45° steps)")
            },
        );
    }

    /// Cut along the line drawn: the selected shapes, or with nothing
    /// selected, any it crosses.
    pub fn finish_knife(&mut self, ed: &mut Editor, cut: &[P]) {
        let sel = ed.sel_indices();
        let targets: Vec<usize> = if sel.is_empty() {
            (0..ed.doc.shapes.len())
                .filter(|&i| self.workable(ed, i))
                .collect()
        } else {
            sel.into_iter().filter(|&i| ed.free(i)).collect()
        };
        let mut pieces = Vec::new();
        match self.edit(ed, |d| {
            pieces = d.knife(&targets, cut)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&pieces);
                self.status = trn!("Cut into {n} piece.", "Cut into {n} pieces.", n = pieces.len());
            }
            Err(e) => self.status = tr!("Nothing cut: {error}.", error = format!("{e:#}")),
        }
    }

    /// What the Eraser rubs out of: the selected objects that can be
    /// changed, or with nothing selected, any.
    pub fn erasable(&self, ed: &Editor) -> Vec<usize> {
        let sel = ed.sel_indices();
        if sel.is_empty() {
            (0..ed.doc.shapes.len())
                .filter(|&i| self.workable(ed, i))
                .collect()
        } else {
            sel.into_iter().filter(|&i| ed.free(i)).collect()
        }
    }

    /// Canvas input and drawing for the Eraser.
    pub fn eraser_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        let px = self.view.scale as f64 / 10.0;
        let size = self.view_tools.build.eraser_mm * 10.0; // design units
        let radius = (size * px / 2.0) as f32;
        let boxing = if self.view_tools.build.dragging() {
            self.view_tools.build.alt
        } else {
            input.mods.alt
        };
        self.want_cursor(if boxing {
            Glyph::Cross(Some(Icon::Eraser))
        } else {
            Glyph::Brush(radius.max(1.5))
        });
        let done = self.build_drag_with(input, rect, true, true);
        // What it's over so far: a band as wide as the eraser, or the box.
        let shade = Color32::from_rgba_unmultiplied(70, 70, 70, 110);
        let b = &self.view_tools.build;
        let pts: Vec<Pos2> = b
            .samples
            .iter()
            .map(|&p| self.view.to_screen(rect, p))
            .collect();
        if b.alt {
            if let [a, c] = pts.as_slice() {
                let r = Rect::from_two_pos(*a, *c);
                overlay.rect_filled(r, 0.0, shade);
                let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
                dashed(overlay, &[&corners[..], &corners[..1]].concat(), RED);
            }
        } else {
            match pts.as_slice() {
                [] => {}
                [dab] => {
                    overlay.circle_filled(*dab, radius, shade);
                }
                _ => {
                    overlay.add(Shape::line(
                        pts.clone(),
                        Stroke::new((radius * 2.0).max(1.5), shade),
                    ));
                    for end in [pts[0], pts[pts.len() - 1]] {
                        overlay.circle_filled(end, radius, shade);
                    }
                }
            }
        }
        if let Some(drawn) = done {
            let boxed = self.view_tools.build.alt;
            self.finish_eraser(ed, &drawn, boxed, px);
        }
        self.hint(if ed.sel_indices().is_empty() {
                tr("Drag over what to rub out · Alt for a box (Shift: a square) · [ and ] size the eraser")
            } else {
                tr("Drag over the selected shapes to rub them out · Alt for a box (Shift: a square) · [ and ] size the eraser")
            },
        );
    }

    /// Rub out what the drag went over: a band along it, or with `boxed`,
    /// the box from its first point to its last.
    pub fn finish_eraser(&mut self, ed: &mut Editor, drawn: &[P], boxed: bool, px: f64) {
        let size = self.view_tools.build.eraser_mm * 10.0;
        let (region, under): (Vec<Polyline>, Box<dyn Fn(P) -> bool>) = if boxed {
            let [a, b] = drawn else { return };
            let (lo, hi) = (
                P::new(a.x.min(b.x), a.y.min(b.y)),
                P::new(a.x.max(b.x), a.y.max(b.y)),
            );
            // (A box too small to see is a slip.)
            if (hi.x - lo.x) * px < 2.0 || (hi.y - lo.y) * px < 2.0 {
                return;
            }
            (
                vec![vec![lo, P::new(hi.x, lo.y), hi, P::new(lo.x, hi.y)]],
                Box::new(move |q: P| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y),
            )
        } else {
            let line = drawn.to_vec();
            (boolean::brush_area(&line, size), Box::new(near_line(line, size / 2.0)))
        };
        let targets = self.erasable(ed);
        let had_selection = !ed.sel_indices().is_empty();
        let mut r = Erased::default();
        // (Nothing rubbed out is no change at all: no step to undo, and
        // what could be redone still can be.)
        let mut nothing = false;
        match self.edit(ed, |d| {
            r = d.erase(&targets, &region, &*under, 2.0 / px)?;
            nothing = r.changed == 0 && r.gone == 0;
            if nothing {
                anyhow::bail!("nothing under the eraser");
            }
            Ok(())
        }) {
            Err(_) if nothing => {
                self.status = if had_selection {
                    tr("Nothing of the selected shapes under the eraser.").into()
                } else {
                    tr("Nothing under the eraser.").into()
                };
            }
            Ok(()) => {
                if had_selection {
                    ed.set_selection(&r.objects);
                }
                let mut said = Vec::new();
                if r.changed > 0 {
                    said.push(trn!(
                        "Erased part of {n} object.",
                        "Erased part of {n} objects.",
                        n = r.changed
                    ));
                }
                if r.gone > 0 {
                    said.push(trn!(
                        "Rubbed out {n} object entirely.",
                        "Rubbed out {n} objects entirely.",
                        n = r.gone
                    ));
                }
                self.status = said.join(" ");
            }
            Err(e) => self.status = tr!("Couldn't erase that: {error}", error = format!("{e:#}")),
        }
    }

    /// The Eraser's bar: its size.
    pub fn eraser_bar(&self) -> crate::editor::bars::Bar {
        crate::editor::bars::Bar {
            id: "eraser",
            items: vec![crate::editor::bars::Item::Number(crate::editor::bars::Number {
                id: "size",
                label: tr("Size").into(),
                value: self.view_tools.build.eraser_mm,
                range: (*BLOB_MM.start(), *BLOB_MM.end()),
                speed: 0.05,
                unit: crate::editor::bars::Unit::Mm,
                tip: Some(tr("How wide the eraser rubs out. [ and ] change it too.").into()),
                name: None,
                late: false,
            })],
        }
    }

    pub fn set_eraser_option(&mut self, change: &crate::editor::bars::Change) {
        if let crate::editor::bars::Change::Set("size", v) = *change
            && v.is_finite()
        {
            self.view_tools.build.eraser_mm = v.clamp(*BLOB_MM.start(), *BLOB_MM.end());
        }
    }

    /// Where a click at `q` would cut: the object (a selected one before
    /// any other, then the one in front), and the place on its outline,
    /// (subpath, segment start, t) and the point itself. A point of the
    /// path near enough is cut at; an open line's ends can't be.
    pub fn scissors_at(&mut self, ed: &mut Editor, q: P, tol: f64) -> Option<(usize, (usize, usize, f64), P)> {
        let rev = ed.doc.rev();
        let boxes = match &self.view_tools.build.scissors_boxes {
            Some((k, b)) if *k == rev && b.len() == ed.doc.shapes.len() => b.clone(),
            _ => {
                let b = Arc::new(ed.doc.shapes.iter().map(crate::editor::objects::shape_bounds).collect::<Vec<_>>());
                self.view_tools.build.scissors_boxes = Some((rev, b.clone()));
                b
            }
        };
        let near = |i: usize| -> bool {
            let b = &boxes[i];
            if q.x < b.min.x - tol || q.x > b.max.x + tol || q.y < b.min.y - tol || q.y > b.max.y + tol {
                return false;
            }
            let close = |r: &[P], closed: bool| {
                let n = r.len();
                let edges = if closed { n } else { n.saturating_sub(1) };
                (0..edges).any(|k| off_line(q, r[k], r[(k + 1) % n]) <= tol)
            };
            match &ed.doc.shapes[i].geometry {
                Geometry::Fill { rings, .. } => rings.iter().any(|r| close(r, true)),
                Geometry::Stroke { lines, .. } => lines.iter().any(|(l, closed)| close(l, *closed)),
            }
        };
        let cuttable = |i: usize| ed.doc.lettering(i).is_none();
        let sel: Vec<usize> = ed
            .sel_indices()
            .into_iter()
            .filter(|&i| ed.free(i) && cuttable(i))
            .collect();
        let rest = (0..ed.doc.shapes.len())
            .rev()
            .filter(|&i| !sel.contains(&i) && self.workable(ed, i) && cuttable(i));
        // (Where an open line ends on another outline, it's the other
        // that's cut: the first that can be.)
        let under: Vec<usize> = sel.iter().copied().chain(rest).filter(|&i| near(i)).collect();
        under.into_iter().find_map(|i| {
            let path = self.outline_of(ed, i)?;
            let (place, at) = cut_place(&path, q, tol)?;
            Some((i, place, at))
        })
    }

    /// Canvas input and drawing for the Scissors.
    pub fn scissors_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        self.want_cursor(Glyph::Cross(Some(Icon::Scissors)));

        let tol = self.tol(f64::from(self.grab_radius(6.0)));
        let cut = input
            .hover_pos()
            .or_else(|| input.interact_pointer_pos())
            .and_then(|pos| self.scissors_at(ed, self.view.to_design(rect, pos), tol));
        if let Some((i, _, at)) = cut
            && let Some(path) = self.outline_of(ed, i)
        {
            // The outline it would cut, and where.
            for sp in path.iter() {
                let mut pts: Vec<Pos2> = Vec::new();
                for (a, b) in sp.segments() {
                    let skip = usize::from(!pts.is_empty());
                    pts.extend(
                        bezier::sample(&sp.cubic(a, b), 16)
                            .into_iter()
                            .skip(skip)
                            .map(|p| self.view.to_screen(rect, p)),
                    );
                }
                overlay.add(Shape::line(pts, Stroke::new(1.5, BLUE)));
            }
            let c = self.view.to_screen(rect, at);
            overlay.circle_filled(c, 4.5, Color32::WHITE);
            overlay.circle_stroke(c, 4.5, Stroke::new(1.5, BLUE));
        }
        if input.clicked() {
            match cut {
                Some((i, (s, a, t), _)) => self.finish_scissors(ed, i, s, a, t),
                None => {
                    self.status = tr("Click on a path's outline to cut it there.").into();
                }
            }
        }
        self.hint(tr("Click a line or satin rail to cut it in two, or a shape's outline to open it there"),
        );
    }

    /// Cut object `i`'s outline there.
    pub fn finish_scissors(&mut self, ed: &mut Editor, i: usize, s: usize, a: usize, t: f64) {
        let closed = self
            .outline_of(ed, i)
            .and_then(|p| p.get(s).map(|sp| sp.closed))
            .unwrap_or(false);
        let mut out = Vec::new();
        match self.edit(ed, |d| {
            out = d.scissors(i, s, a, t)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&out);
                self.status = if closed {
                    tr("Opened the outline there: it starts and ends at the cut.").into()
                } else {
                    tr("Cut the line in two.").into()
                };
            }
            Err(e) => self.status = tr!("Couldn't cut there: {error}", error = format!("{e:#}")),
        }
    }

    /// Canvas input and drawing for the Blob Brush.
    pub fn blob_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        let px = self.view.scale as f64 / 10.0;
        let size = self.view_tools.build.blob_mm * 10.0; // design units
        let radius = (size * px / 2.0) as f32;
        self.want_cursor(Glyph::Brush(radius.max(1.5)));
        let color = ed.new_shape_color();
        let ink = Color32::from_rgb(color[0], color[1], color[2]);
        let done = self.build_drag(input, rect, false);
        // The paint so far, as wide as the brush.
        let line: Vec<Pos2> = self
            .view_tools
            .build
            .samples
            .iter()
            .map(|&p| self.view.to_screen(rect, p))
            .collect();
        match line.as_slice() {
            [] => {}
            [dab] => {
                overlay.circle_filled(*dab, radius, ink.gamma_multiply(0.55));
            }
            _ => {
                overlay.add(Shape::line(
                    line.clone(),
                    Stroke::new((radius * 2.0).max(1.5), ink.gamma_multiply(0.55)),
                ));
                for end in [line[0], line[line.len() - 1]] {
                    overlay.circle_filled(end, radius, ink.gamma_multiply(0.55));
                }
            }
        }
        if let Some(drawn) = done {
            self.finish_blob(ed, &drawn, px);
        }
        self.hint(tr("Paint a filled shape: it joins the fills in the same thread that it touches · [ and ] size the brush"),
        );
    }

    /// The line painted, smoothed as the Brush's is, as a line of points.
    pub fn blob_line(&self, samples: &[P], px: f64) -> Vec<P> {
        if samples.len() < 3 {
            return samples.to_vec();
        }
        let s = self.view_tools.build.blob_smooth.clamp(0.0, 100.0) / 100.0;
        let (tol, passes) = ((0.6 + 7.4 * s) / px, (s * 4.0).round() as usize);
        let Some(sp) = bezier::fit_stroke(samples, tol, passes, false) else {
            return samples.to_vec();
        };
        let mut line: Vec<P> = Vec::new();
        for (a, b) in sp.segments() {
            let c = sp.cubic(a, b);
            let n = if c[1] == c[0] && c[2] == c[3] { 1 } else { 24 };
            let skip = usize::from(!line.is_empty());
            line.extend(bezier::sample(&c, n).into_iter().skip(skip));
        }
        if line.len() < 2 {
            samples.to_vec()
        } else {
            line
        }
    }

    /// Add the paint: a new fill, or more of the fills it touches.
    pub fn finish_blob(&mut self, ed: &mut Editor, samples: &[P], px: f64) {
        let size = self.view_tools.build.blob_mm * 10.0;
        let region = boolean::brush_area(&self.blob_line(samples, px), size);
        let among: Vec<usize> = (0..ed.doc.shapes.len())
            .filter(|&i| self.workable(ed, i))
            .collect();
        let color = ed.new_shape_color();
        let (mut idx, mut joined) = (0, false);
        match self.edit(ed, |d| {
            (idx, joined) = d.blob(&region, color, &among)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                self.status = if joined {
                    tr("Painted onto the fill it touched.").into()
                } else {
                    tr("Painted a new fill.").into()
                };
            }
            Err(e) => self.status = tr!("Couldn't paint that: {error}", error = format!("{e:#}")),
        }
    }

    /// The Blob Brush's bar: its size, and how smooth.
    pub fn blob_bar(&self) -> crate::editor::bars::Bar {
        let b = &self.view_tools.build;
        crate::editor::bars::Bar {
            id: "blob",
            items: vec![
                crate::editor::bars::Item::Number(crate::editor::bars::Number {
                    id: "size",
                    label: tr("Size").into(),
                    value: b.blob_mm,
                    range: (*BLOB_MM.start(), *BLOB_MM.end()),
                    speed: 0.05,
                    unit: crate::editor::bars::Unit::Mm,
                    tip: Some(tr("How wide the brush paints. [ and ] change it too.").into()),
                    name: None,
                    late: false,
                }),
                crate::editor::bars::Item::Slider {
                    id: "smoothness",
                    label: tr("Smoothness").into(),
                    value: b.blob_smooth,
                    home: BLOB_SMOOTH,
                    range: (0.0, 100.0),
                    tip: tr("How much of the hand's wobble is taken out").into(),
                },
            ],
        }
    }

    pub fn set_blob_option(&mut self, change: &crate::editor::bars::Change) {
        match *change {
            crate::editor::bars::Change::Set("size", v) if v.is_finite() => {
                self.view_tools.build.blob_mm = v.clamp(*BLOB_MM.start(), *BLOB_MM.end());
            }
            crate::editor::bars::Change::Set("smoothness", v) if v.is_finite() => {
                self.view_tools.build.blob_smooth = v.clamp(0.0, 100.0);
            }
            _ => {}
        }
    }

    /// The shapes the Shape Builder works on (the selected filled shapes
    /// that can be changed), and the faces they divide each other into:
    /// found once for a document and a selection.
    pub fn builder_faces(&mut self, ed: &mut Editor) -> (Arc<[usize]>, Arc<[Face]>) {
        let sel: Vec<usize> = ed
            .sel_indices()
            .into_iter()
            .filter(|&i| ed.free(i) && ed.doc.builds(i))
            .collect();
        let key = (
            ed.doc.rev(),
            sel.iter()
                .map(|&i| (ed.doc.shapes[i].uid, i))
                .collect::<Vec<_>>(),
        );
        if let Some((k, inputs, faces)) = &self.view_tools.build.faces
            && *k == key
        {
            return (inputs.clone(), faces.clone());
        }
        let (inputs, faces) = ed.doc.builder_faces(&sel);
        let inputs: Arc<[usize]> = inputs.into();
        let faces: Arc<[Face]> = faces.into();
        self.view_tools.build.faces = Some((key, inputs.clone(), faces.clone()));
        (inputs, faces)
    }

    /// Canvas input and drawing for the Shape Builder.
    pub fn builder_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        self.want_cursor(Glyph::Cross(Some(Icon::ShapeBuilder)));
        let (inputs, faces) = self.builder_faces(ed);
        if inputs.is_empty() {
            self.view_tools.build.samples.clear();
            self.hint(tr("Select overlapping shapes first (V), then drag across their parts here"),
            );
            return;
        }
        let done = self.build_drag(input, rect, false);
        let b = &self.view_tools.build;
        let dragging = b.dragging();
        // Taking away: Alt as it was at the press, or as it is now.
        let erase = if dragging {
            b.alt
        } else {
            input.mods.alt
        };
        let color = if erase { RED } else { BLUE };
        // The faces the drag has reached; or with nothing held, the one
        // under the pointer.
        let mut over: Vec<usize> = Vec::new();
        if dragging {
            for &p in &b.samples {
                if let Some(f) = faces.iter().position(|f| f.contains(p))
                    && !over.contains(&f)
                {
                    over.push(f);
                }
            }
        } else if let Some(at) = input.hover_pos() {
            let p = self.view.to_design(rect, at);
            over.extend(faces.iter().position(|f| f.contains(p)));
        }
        for &f in &over {
            let rings: Vec<Vec<Pos2>> = faces[f]
                .rings
                .iter()
                .map(|r| r.iter().map(|&p| self.view.to_screen(rect, p)).collect())
                .collect();
            for seg in hatch(&rings, 5.0) {
                overlay.line_segment(seg, Stroke::new(1.0, color));
            }
            for r in rings {
                overlay.add(loop_line(r, Stroke::new(1.5, color)));
            }
        }
        if b.samples.len() > 1 {
            let trail: Vec<Pos2> = b
                .samples
                .iter()
                .map(|&p| self.view.to_screen(rect, p))
                .collect();
            overlay.add(Shape::line(trail, Stroke::new(1.0, color)));
        }
        if let Some(along) = done {
            let erase = self.view_tools.build.alt;
            self.finish_builder(ed, &inputs, &along, erase);
        }
        self.hint(tr("Drag across parts to make one shape of them · click a part to make it a shape of its own · Alt takes parts away"),
        );
    }

    /// Join (or take away) the parts the drag went across.
    pub fn finish_builder(&mut self, ed: &mut Editor, inputs: &[usize], along: &[P], erase: bool) {
        // What else was selected (a line, say) stays selected.
        let others: Vec<usize> = ed
            .sel_indices()
            .into_iter()
            .filter(|i| !inputs.contains(i))
            .map(|i| ed.doc.shapes[i].uid)
            .collect();
        let mut out = Vec::new();
        // (A drag that crossed no part of them is no mistake: nothing.)
        if self
            .edit(ed, |d| {
                out = d.shape_builder(inputs, along, erase)?;
                Ok(())
            })
            .is_ok()
        {
            out.extend(ed.uid_indices(&others));
            ed.set_selection(&out);
            self.status = if erase {
                tr("Took those parts away.").into()
            } else {
                tr("Made one shape of those parts.").into()
            };
        }
    }

    pub(crate) fn cancel_build(&mut self) {
        if self.view_tools.build.bucket.clicked.is_some() {
            self.status.clear();
        }
        self.view_tools.build.cancel();
    }

    /// The objects the Paint Bucket pours between: all that show and are
    /// sewn.
    pub fn bucket_among(&self, ed: &Editor) -> Vec<usize> {
        (0..ed.doc.shapes.len())
            .filter(|&i| {
                let p = &ed.doc.shapes[i].params;
                !p.hidden() && p.kind != Some(crate::params::Kind::Skip)
            })
            .collect()
    }

    /// The areas the Paint Bucket can fill on `ground`, if they're found:
    /// if not, they're being found (the window is drawn again till then).
    fn bucket_areas(&mut self, ed: &Editor, among: &[usize], ground: Option<usize>) -> (BucketKey, Option<Areas>) {
        let gap = self.view_tools.build.bucket_gap_mm * 10.0;
        let uid = |i: usize| ed.doc.shapes[i].uid;
        let key: BucketKey = (
            ed.doc.rev(),
            gap.to_bits(),
            among.iter().map(|&i| uid(i)).collect(),
            ground.map(uid),
        );
        let b = &mut self.view_tools.build.bucket;
        if let Some((_, areas)) = b.found.iter().find(|f| f.0 == key) {
            // (A search still going is for somewhere the pointer has left.)
            b.search = None;
            return (key, Some(areas.clone()));
        }
        if b.search.as_ref().is_none_or(|s| s.key != key) {
            let (tx, done) = std::sync::mpsc::channel();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            // (The one before, for another ground, is told to stop.)
            b.search = Some(BucketSearch { key: key.clone(), done, stop: stop.clone() });
            let (doc, among) = (ed.doc.clone(), among.to_vec());
            let find = move || {
                let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
                let _ = tx.send(doc.bucket_areas(&among, ground, gap, &stopped));
            };
            // (No threads in a browser: there, it's found here.)
            #[cfg(target_arch = "wasm32")]
            find();
            #[cfg(not(target_arch = "wasm32"))]
            if std::thread::Builder::new().name("paint-bucket".into()).spawn(find).is_err() {
                b.search = None;
                return (key, None);
            }
        }
        // (Waiting reads the clock, which a browser hasn't got here: there
        // it's found already.)
        let got = b.search.as_ref().map(|s| match s.done.try_recv() {
            Ok(areas) => Ok(areas),
            Err(_) => s.done.recv_timeout(BUCKET_WAIT),
        });
        match got {
            Some(Ok(areas)) => {
                let areas: Areas = areas.into();
                b.search = None;
                if b.found.len() >= GROUNDS_KEPT {
                    b.found.remove(0);
                }
                b.found.push((key.clone(), areas.clone()));
                (key, Some(areas))
            }
            Some(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => {
                self.repaint = true;
                (key, None)
            }
            // (It failed: there's nothing to fill, and it isn't tried again.)
            _ => {
                b.search = None;
                if b.found.len() >= GROUNDS_KEPT {
                    b.found.remove(0);
                }
                b.found.push((key.clone(), Arc::new([])));
                (key, Some(Arc::new([])))
            }
        }
    }

    /// Canvas input and drawing for the Paint Bucket: the area under the
    /// pointer hatched, and a click fills it.
    pub fn bucket_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        self.want_cursor(Glyph::Cross(Some(Icon::PaintBucket)));
        self.hint(tr("Click inside an area that shapes or lines enclose to make a filled shape of it"));
        let among = self.bucket_among(ed);
        let click = input
            .clicked()
            .then(|| input.interact_pointer_pos())
            .flatten()
            .map(|pos| self.view.to_design(rect, pos));
        // (A click waiting for its areas goes before where the pointer is
        // now, which may be over another object.)
        let waiting = self.view_tools.build.bucket.clicked.clone();
        let at = match (click, &waiting) {
            (Some(p), _) => Some(p),
            (None, Some((_, p))) => Some(*p),
            _ => input.hover_pos().map(|pos| self.view.to_design(rect, pos)),
        };
        let Some(at) = at else {
            return;
        };
        let ground = ed.doc.bucket_ground(&among, at);
        let (key, areas) = self.bucket_areas(ed, &among, ground);
        // (An edit or another gap since the click: it was for what was.)
        let clicked = click.is_some() || waiting.as_ref().is_some_and(|(k, _)| *k == key);
        self.view_tools.build.bucket.clicked = None;
        // (A click dropped for that isn't still being looked for.)
        if waiting.is_some() && !clicked && self.status == tr("Finding what encloses that spot…") {
            self.status.clear();
        }
        let Some(areas) = areas else {
            if clicked {
                self.view_tools.build.bucket.clicked = Some((key, at));
                self.status = tr("Finding what encloses that spot…").into();
            }
            return;
        };
        let area = ed.doc.bucket_area_at(&areas, ground, at);
        if clicked {
            self.finish_bucket(ed, area.map(|k| &areas[k][..]), &among, ground);
            return;
        }
        if let Some(k) = area {
            let rings: Vec<Vec<Pos2>> = areas[k]
                .iter()
                .map(|r| r.iter().map(|&p| self.view.to_screen(rect, p)).collect())
                .collect();
            for seg in hatch(&rings, 5.0) {
                overlay.line_segment(seg, Stroke::new(1.0, BLUE));
            }
            for r in rings {
                overlay.add(loop_line(r, Stroke::new(1.5, BLUE)));
            }
        }
    }

    /// Fill `area`, if there's one, on `ground`: a new filled shape,
    /// selected.
    fn finish_bucket(&mut self, ed: &mut Editor, area: Option<&[Polyline]>, among: &[usize], ground: Option<usize>) {
        let b = &self.view_tools.build;
        let (gap, overlap) = (b.bucket_gap_mm * 10.0, b.bucket_overlap_mm * 10.0);
        let color = ed.new_shape_color();
        let mut idx = 0;
        let filled = area.is_some_and(|area| {
            self.edit(ed, |d| {
                idx = d.pour(area, among, ground, gap, overlap, color)?;
                Ok(())
            })
            .is_ok()
        });
        if filled {
            ed.set_selection(&[idx]);
            self.status = tr("Filled the enclosed area with a new shape.").into();
        } else {
            self.status = tr("Nothing encloses that spot: click inside an outline, or close more of its gaps.").into();
        }
    }

    /// The Paint Bucket's bar: the gaps it closes, and how far the fill
    /// runs under what's round it.
    pub fn bucket_bar(&self) -> crate::editor::bars::Bar {
        let b = &self.view_tools.build;
        crate::editor::bars::Bar {
            id: "bucket",
            items: vec![
                crate::editor::bars::Item::Number(crate::editor::bars::Number {
                    id: "gap",
                    label: tr("Close gaps").into(),
                    value: b.bucket_gap_mm,
                    range: (*BUCKET_GAP_MM.start(), *BUCKET_GAP_MM.end()),
                    speed: 0.05,
                    unit: crate::editor::bars::Unit::Mm,
                    tip: Some(tr("Breaks in an outline narrower than this are closed, so the fill stays inside").into()),
                    name: None,
                    late: false,
                }),
                crate::editor::bars::Item::Number(crate::editor::bars::Number {
                    id: "overlap",
                    label: tr("Overlap").into(),
                    value: b.bucket_overlap_mm,
                    range: (*BUCKET_OVERLAP_MM.start(), *BUCKET_OVERLAP_MM.end()),
                    speed: 0.05,
                    unit: crate::editor::bars::Unit::Mm,
                    tip: Some(tr("How far the fill runs under the outline round it, so no fabric shows between them").into()),
                    name: None,
                    late: false,
                }),
            ],
        }
    }

    pub fn set_bucket_option(&mut self, change: &crate::editor::bars::Change) {
        let b = &mut self.view_tools.build;
        match *change {
            crate::editor::bars::Change::Set("gap", v) if v.is_finite() => {
                b.bucket_gap_mm = v.clamp(*BUCKET_GAP_MM.start(), *BUCKET_GAP_MM.end());
            }
            crate::editor::bars::Change::Set("overlap", v) if v.is_finite() => {
                b.bucket_overlap_mm = v.clamp(*BUCKET_OVERLAP_MM.start(), *BUCKET_OVERLAP_MM.end());
            }
            _ => {}
        }
    }
}
