//! The Satin Column tool (Shift+P): a satin drawn as a ladder. Click one
//! edge of the column, then the other, and on down it: each pair of
//! clicks is a rung, the line one stitch lies along, so the way the
//! stitches lean is set as the column is drawn. (Wilcom's Column A, Hatch's
//! Digitize Blocks, Embrilliance's Left/Right input.) An edge runs
//! straight between its corners and curves through its curve points, as
//! the Curvature tool's paths do.
//!
//! - The clicks are those of the program people come from
//!   ([`corner_first`]). On Windows and Linux, Wilcom's and Hatch's: a
//!   click places a corner point, a right-click (or Alt-click) a curve
//!   point. On a Mac, where neither runs and a right button is little
//!   used, Embrilliance's: a click places a curve point, Alt-click or
//!   Control-click a corner, and a right-click ends the column.
//! - The two points of a pair needn't be the same kind. Either edge can
//!   be clicked first: a pair that would cross the column over is taken
//!   the other way round.
//! - Drag a point to move it. Double-click it, or Alt-click it, to turn
//!   it between corner and curve.
//! - Backspace takes back the last point.
//! - Enter or Escape ends the column, as does taking another tool: two
//!   pairs or more are a satin (a point without its partner is left out).
//!
//! What it makes is one object and one undo step: a two-rail satin, its
//! rails and rungs a path like any other, as Object › Break into Columns
//! makes them. Direct Selection moves a rung's ends or a rail's points
//! afterwards.

use crate::bezier;
use crate::editor::Editor;
use crate::editor::cursor::Glyph;
use crate::editor::input::CanvasInput;
use crate::editor::overlay::Overlay;
use crate::editor::tool::Tool;
use crate::editor::workspace::Workspace;
use crate::geom::P;
use crate::i18n::tr;
use epaint::emath::{Pos2, Rect, Vec2};
use epaint::{Color32, Shape, Stroke, StrokeKind};

const BLUE: Color32 = Color32::from_rgb(40, 140, 255);
/// How near a press has to be to a point to be on it, and how far a press
/// on one has to move to drag it (screen points).
const REACH: f32 = 5.0;
const DRAG: f32 = 3.0;

/// Whose clicks the tool takes where nothing says otherwise: Wilcom's (a
/// click is a corner point, a right-click a curve point) where Wilcom and
/// Hatch run, or Embrilliance's (a click is a curve point, a click with Alt
/// or Control a corner, a right-click ends the column) on a Mac and an iPad.
/// (The workspace's `wilcom_clicks`.)
pub fn wilcom_clicks_here() -> bool {
    !cfg!(any(target_os = "macos", target_os = "ios"))
}

/// The column being drawn.
#[derive(Default)]
pub struct ColumnDraw {
    /// Its points in the order clicked (design units), each with whether
    /// it's a corner: one edge's, then the other's, pair by pair.
    pub pts: Vec<(P, bool)>,
    /// A point pressed on: which, where the press was, and whether it has
    /// moved far enough to be dragging it.
    pub grab: Option<(usize, Pos2, bool)>,
    /// The press still down placed the last point.
    pub placed: bool,
}

impl ColumnDraw {
    /// Take back what the press still down did: the point it placed, or
    /// its hold on one.
    pub fn call_off(&mut self) {
        self.grab = None;
        if std::mem::take(&mut self.placed) {
            self.pts.pop();
        }
    }

    /// The pairs so far: a point on each edge.
    pub fn pairs(&self) -> Vec<[(P, bool); 2]> {
        self.pts.chunks_exact(2).map(|c| [c[0], c[1]]).collect()
    }

    /// The pair just finished, turned round if it crosses the column over:
    /// its points go to whichever edges are nearer, so either edge can be
    /// clicked first.
    fn untwist(&mut self) {
        let n = self.pts.len();
        if n < 4 || n % 2 != 0 {
            return;
        }
        let (pa, pb, a, b) = (self.pts[n - 4].0, self.pts[n - 3].0, self.pts[n - 2].0, self.pts[n - 1].0);
        if pa.dist(b) + pb.dist(a) < pa.dist(a) + pb.dist(b) {
            self.pts.swap(n - 2, n - 1);
        }
    }
}

/// A subpath as a line on screen.
fn trace(sp: &bezier::SubPath, to: impl Fn(P) -> Pos2) -> Vec<Pos2> {
    let mut pts: Vec<Pos2> = Vec::new();
    for (a, b) in sp.segments() {
        let c = sp.cubic(a, b);
        let n = if c[1] == c[0] && c[2] == c[3] { 1 } else { 20 };
        let skip = usize::from(!pts.is_empty());
        pts.extend(bezier::sample(&c, n).into_iter().skip(skip).map(&to));
    }
    pts
}

/// What Shift squares the next point of a column to: its partner across
/// the column, or the point before it down its own edge.
fn column_from(pts: &[(P, bool)]) -> Option<P> {
    if pts.len() % 2 == 1 {
        pts.last().map(|p| p.0)
    } else {
        pts.len().checked_sub(2).map(|k| pts[k].0)
    }
}

impl Workspace {
    /// The Satin Column tool on the canvas `rect`: the column so far
    /// drawn into `overlay`.
    pub fn column(&mut self, ed: &mut Editor, input: &CanvasInput, rect: Rect, overlay: &mut Overlay) {
        self.snap_targets(ed, None, false);
        let wilcom = self.wilcom_clicks;
        let (pressed, down, alt, shift, press_pos, pos) = (
            input.primary_pressed(),
            input.primary_down(),
            // The other kind of point: Alt and, as in Embrilliance,
            // Control. (Not Wilcom's Control, which is something else.)
            input.mods.alt || (!wilcom && input.mods.ctrl),
            // Shift: the new point square to its partner or straight
            // on down its edge, in 45° steps (as with the Pen).
            input.mods.shift,
            input.press_origin,
            input.interact,
        );
        // What a click places, and what one with Alt held does.
        let corner = wilcom != alt;
        let view = self.view;
        let reach = self.grab_radius(REACH);
        let to = |p: P| view.to_screen(rect, p);
        let on = |pts: &[(P, bool)], at: Pos2| {
            pts.iter()
                .position(|&(p, _)| (to(p) - at).length() <= reach)
        };
        let hover = pos.filter(|_| input.hovered());
        let over = hover.and_then(|at| on(&self.column.pts, at));

        // ---- Press. (Not while Space pans the view.)
        let panning = !input.keyboard_taken && input.space_held;
        if pressed
            && input.hovered()
            && !panning
            && let Some(at) = press_pos.or(pos)
        {
            match on(&self.column.pts, at) {
                Some(i) => {
                    let d = &mut self.column;
                    if alt {
                        d.pts[i].1 = !d.pts[i].1;
                    } else {
                        d.grab = Some((i, at, false));
                    }
                }
                None => {
                    self.column_place(rect, at, corner, shift);
                    self.column.placed = true;
                }
            }
        }
        // ---- A right-click. Wilcom's: a curve point, or the point under
        // it a curve. Embrilliance's: the column ends. (A click, not a
        // press: a drag with that button moves the view.)
        if input.secondary_clicked()
            && !panning
            && let Some(at) = pos
        {
            if !wilcom {
                self.finish_column(ed);
            } else if let Some(i) = on(&self.column.pts, at) {
                self.column.pts[i].1 = false;
            } else {
                self.column_place(rect, at, false, shift);
            }
        }
        // ---- A point being dragged: its edge follows.
        if down
            && let Some((i, from, moved)) = self.column.grab
            && let Some(at) = pos
            && (moved || (at - from).length() >= DRAG)
        {
            let others: Vec<P> = self
                .column
                .pts
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, p)| p.0)
                .collect();
            let q = self.snap_point(self.view.to_design(rect, at), None, false, &others);
            let d = &mut self.column;
            d.grab = Some((i, from, true));
            if let Some(p) = d.pts.get_mut(i) {
                p.0 = q;
            }
            self.repaint = true;
        }
        if !down {
            self.column.grab = None;
            self.column.placed = false;
        }
        // ---- Double-click a point: a corner, or smooth again.
        if input.double_clicked()
            && !alt
            && let Some(i) = pos.and_then(|at| on(&self.column.pts, at))
        {
            let d = &mut self.column;
            d.pts[i].1 = !d.pts[i].1;
        }

        // ---- The ladder so far; while nothing's held, on to the pointer
        // (as the next click would make it, snapped as click placement does).
        let preview_pt = if !self.column.pts.is_empty()
            && !down
            && over.is_none()
            && let Some(at) = hover
        {
            let raw = self.view.to_design(rect, at);
            let own: Vec<P> = self.column.pts.iter().map(|p| p.0).collect();
            let from = column_from(&self.column.pts);
            Some(self.snap_point(raw, from, shift, &own))
        } else {
            None
        };
        let d = &self.column;
        let mut shown = d.pts.clone();
        if let Some(q) = preview_pt {
            shown.push((q, corner));
            let mut next = ColumnDraw { pts: shown, ..Default::default() };
            next.untwist();
            shown = next.pts;
        }
        let edge = |k: usize| -> Vec<(P, bool)> { shown.iter().skip(k).step_by(2).copied().collect() };
        for pts in [edge(0), edge(1)] {
            if pts.len() >= 2 {
                let line = trace(&bezier::curvature_spline(&pts, false), to);
                overlay.add(Shape::line(line, Stroke::new(1.0, BLUE)));
            }
        }
        // Its rungs: the stitch at each pair. (And half of one, from a
        // point to where its partner would go.)
        let rung = Stroke::new(1.0, BLUE.gamma_multiply(0.6));
        for pair in shown.chunks_exact(2) {
            overlay.line_segment([to(pair[0].0), to(pair[1].0)], rung);
        }
        for (k, &(p, corner)) in d.pts.iter().enumerate() {
            let c = to(p);
            let fill = if k + 1 == d.pts.len() { BLUE } else { Color32::WHITE };
            // Round for a smooth point, square for a corner.
            if corner {
                let r = Rect::from_center_size(c, Vec2::splat(6.0));
                overlay.rect_filled(r, 0.0, fill);
                overlay.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), StrokeKind::Inside);
            } else {
                overlay.circle_filled(c, 3.0, fill);
                overlay.circle_stroke(c, 3.0, Stroke::new(1.0, BLUE));
            }
        }
        self.want_cursor(Glyph::Pen(match over {
            Some(_) if alt => "^",
            _ => "=",
        }));
        self.hint(match (d.pts.len(), wilcom) {
                (0, true) => tr("Click one edge of the column, then the other: each pair is a stitch across it · click for a corner, right-click for a curve"),
                (0, false) => tr("Click one edge of the column, then the other: each pair is a stitch across it"),
                (n, _) if n % 2 == 1 => tr("Click the other edge: the stitch here lies from point to point · Shift: square across, or 45° steps"),
                (_, true) => tr("Click the next pair, further along (click: a corner, right-click: a curve, Shift: 45° steps) · drag a point to move it · Backspace takes the last one back · Enter ends the column"),
                (_, false) => tr("Click the next pair, further along (Alt-click: a corner, Shift: 45° steps) · drag a point to move it · Backspace takes the last one back · Enter ends the column"),
            });
    }

    /// Whether a right-click on the canvas is the tool's just now, and
    /// not the canvas's menu: Wilcom's curve point, or the end of a column
    /// begun with Embrilliance's clicks.
    pub fn column_right_click(&self) -> bool {
        self.tool == Tool::Column && (self.wilcom_clicks || !self.column.pts.is_empty())
    }

    /// A new point of the column at `at` on screen, snapped: a corner in
    /// its edge, or a curve point.
    fn column_place(&mut self, rect: Rect, at: Pos2, corner: bool, shift: bool) {
        let raw = self.view.to_design(rect, at);
        let own: Vec<P> = self.column.pts.iter().map(|p| p.0).collect();
        let from = column_from(&self.column.pts);
        let q = self.snap_point(raw, from, shift, &own);
        let d = &mut self.column;
        d.pts.push((q, corner));
        d.untwist();
    }

    /// Backspace: take back the column's last point.
    pub fn column_back(&mut self) {
        let d = &mut self.column;
        d.pts.pop();
        d.grab = None;
        d.placed = false;
    }

    /// End the column being drawn: a new satin object, or nothing (and a
    /// word why) if there's too little of it.
    pub fn finish_column(&mut self, ed: &mut Editor) {
        let d = &mut self.column;
        let pairs = d.pairs();
        let any = !d.pts.is_empty();
        *d = Default::default();
        if !any {
            return;
        }
        if pairs.len() < 2 {
            self.status = tr("A column needs two pairs of points: nothing drawn.").into();
            return;
        }
        let n = pairs.len();
        let color = ed.new_shape_color();
        let mut idx = 0;
        match self.edit(ed, |d| {
            idx = d.add_column(&pairs, color)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                self.status = crate::trn!(
                    "Drew a satin column with {n} rung.",
                    "Drew a satin column with {n} rungs.",
                    n = n
                );
            }
            Err(e) => self.status = crate::tr!("Couldn't add the column: {error}", error = format!("{e:#}")),
        }
    }
}
