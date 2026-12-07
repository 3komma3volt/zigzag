//! The Curvature tool (Shift+`): click points and the curve runs smoothly
//! through them. There are no handles to pull, and nothing to hold down:
//! each stretch of three points follows the circle through them
//! (`bezier::curvature_spline`). After VectorCraft's (and Illustrator's):
//!
//! - A click adds a smooth point; Alt-click adds a corner. Double-click a
//!   point, or Alt-click it, to turn it between the two.
//! - Drag a point and the whole curve follows.
//! - Click the first point (of three or more) to close the shape: that's
//!   a fill. Enter or Escape ends the line where it is: that's a run.
//!   Taking another tool ends it too.
//! - Backspace takes out the point last touched.
//!
//! Like the Pen's, the path is the tool's until it's ended, and then one
//! object and one undo step.
//!
//! It edits the selected object's path too, whatever drew it, keeping its
//! shape except where it's edited (VectorCraft's rules, `bezier::curvature_*`).
//! There are no handles to pull here either:
//!
//! - Click a point to make it the current one; drag it and only the two
//!   stretches at it re-curve. Double-click it, or Alt-click it, to turn it
//!   between smooth and corner. Backspace takes it out, the curve following
//!   the points that are left.
//! - Click the outline to add a smooth point there, and drag it at once.
//! - While the current point is an end of an open path, clicks go on from
//!   it, and a click on its other end closes it. Enter or Escape lets go
//!   of the point.
//!
//! Each of these is one undo step.

use crate::app::{Studio, Tool};
use crate::cursors::Glyph;
use crate::path_edit::{LINE_COLOR, LineSlot};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke};
use std::rc::Rc;
use zigzag::bezier::{self, Anchor, AnchorRef, BezPath, EndCurve, SubPath};
use zigzag::geom::P;
use zigzag::i18n::tr;
use zigzag::params::Kind;

const BLUE: Color32 = Color32::from_rgb(40, 140, 255);
/// How near a press has to be to a point to be on it, and how far a press
/// on one has to move to drag it (screen points).
const REACH: f32 = 5.0;
const DRAG: f32 = 3.0;

/// The path being drawn.
#[derive(Default)]
pub struct CurveDraw {
    /// Its points (design units), and whether each is a corner.
    pub pts: Vec<(P, bool)>,
    /// The point last touched: Backspace takes it out.
    current: Option<usize>,
    /// A point pressed on: which, where the press was, and whether it has
    /// moved far enough to be dragging it.
    grab: Option<(usize, Pos2, bool)>,
    /// Where a shape was closed, and until when a press there is the
    /// rest of the double-click that closed it: not the first point of
    /// another.
    closed_at: Option<(Pos2, f64)>,
    /// The press still down placed the last point.
    placed: bool,
    /// A point of the selected object's path that the press still down
    /// is on.
    pub(crate) held: Option<Held>,
    /// The end the last click put on the selected object's path, or the
    /// one last turned between smooth and corner.
    went_on: Option<Placed>,
}

/// A point of the selected object's path under a press.
pub(crate) struct Held {
    /// The path as it was at the press (with the point the press added).
    path: BezPath,
    at: AnchorRef,
    from: Pos2,
    moved: bool,
    /// The press added the point: it's kept wherever it's let go.
    added: bool,
    /// Shape UID and document revision when the drag started, to guard
    /// against committing onto a different tab/document or stale state.
    uid: usize,
    rev: u64,
    /// The path as the drag has it.
    shown: BezPath,
}

/// An end of an open path that goes on as this tool's own points do:
/// curving through its neighbours, or as a corner. (Any other end keeps
/// the curve it has.) It's that end while the path has as many points.
#[derive(Clone, Copy, PartialEq)]
struct Placed {
    uid: usize,
    sub: usize,
    start: bool,
    anchors: usize,
    corner: bool,
}

impl CurveDraw {
    /// Take back what the press still down did: the point it placed, or
    /// its hold on one.
    pub(crate) fn call_off(&mut self) {
        self.grab = None;
        self.held = None;
        if std::mem::take(&mut self.placed) {
            self.pts.pop();
            self.current = self.pts.len().checked_sub(1);
        }
    }
}

/// A subpath as a line on screen.
fn trace(sp: &SubPath, to: impl Fn(P) -> Pos2) -> Vec<Pos2> {
    let mut pts: Vec<Pos2> = Vec::new();
    for (a, b) in sp.segments() {
        let c = sp.cubic(a, b);
        let n = if c[1] == c[0] && c[2] == c[3] { 1 } else { 20 };
        let skip = usize::from(!pts.is_empty());
        pts.extend(bezier::sample(&c, n).into_iter().skip(skip).map(&to));
    }
    pts
}

impl Studio {
    /// Canvas input and drawing for the Curvature tool.
    pub fn curvature_canvas(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        painter: &egui::Painter,
        rect: Rect,
    ) {
        self.snap_targets(None, false);
        let (pressed, down, alt, shift, press_pos, pos, now) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers.alt,
                // Shift: the new point straight on from the last, in 45°
                // steps (as with the Pen).
                i.modifiers.shift,
                i.pointer.press_origin(),
                i.pointer.interact_pos(),
                i.time,
            )
        });
        // With no path being drawn, the selected object's is the tool's.
        if self.view_tools.curve.pts.is_empty()
            && self.curvature_edit(ui, resp, painter, rect)
        {
            return;
        }
        let view = self.view;
        let to = |p: P| view.to_screen(rect, p);
        // The drawn point under a place on screen (the first, in the order
        // they were drawn).
        let on = |pts: &[(P, bool)], at: Pos2| {
            pts.iter()
                .position(|&(p, _)| (to(p) - at).length() <= REACH)
        };
        let hover = pos.filter(|_| resp.hovered());
        let over = hover.and_then(|at| on(&self.view_tools.curve.pts, at));
        let closable = |pts: &[(P, bool)]| pts.len() >= 3;

        // ---- Press. (Not while Space pans the view.)
        let panning = !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_down(Key::Space));
        if pressed
            && resp.hovered()
            && !panning
            && let Some(at) = press_pos.or(pos)
            && !self
                .view_tools
                .curve
                .closed_at
                .is_some_and(|(p, until)| now < until && (p - at).length() <= 2.0 * REACH)
        {
            match on(&self.view_tools.curve.pts, at) {
                Some(i) => {
                    let d = &mut self.view_tools.curve;
                    d.current = Some(i);
                    let close = !alt && i == 0 && closable(&d.pts);
                    if alt {
                        d.pts[i].1 = !d.pts[i].1;
                    } else if close {
                        d.closed_at = Some((at, now + 0.4));
                    } else {
                        d.grab = Some((i, at, false));
                    }
                    if close {
                        self.finish_curvature(true);
                    }
                }
                None => {
                    let raw = self.view.to_design(rect, at);
                    let own: Vec<P> = self.view_tools.curve.pts.iter().map(|p| p.0).collect();
                    let q = self.snap_point(raw, own.last().copied(), shift, &own);
                    let d = &mut self.view_tools.curve;
                    d.pts.push((q, alt));
                    d.current = Some(d.pts.len() - 1);
                    d.placed = true;
                }
            }
        }
        // ---- A point being dragged: the whole curve follows.
        if down
            && let Some((i, from, moved)) = self.view_tools.curve.grab
            && let Some(at) = pos
            && (moved || (at - from).length() >= DRAG)
        {
            let others: Vec<P> = self
                .view_tools
                .curve
                .pts
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, p)| p.0)
                .collect();
            let q = self.snap_point(self.view.to_design(rect, at), None, false, &others);
            let d = &mut self.view_tools.curve;
            d.grab = Some((i, from, true));
            if let Some(p) = d.pts.get_mut(i) {
                p.0 = q;
            }
            ui.ctx().request_repaint();
        }
        if !down {
            self.view_tools.curve.grab = None;
            self.view_tools.curve.placed = false;
        }
        // ---- Double-click a point: a corner, or smooth again.
        if resp.double_clicked()
            && !alt
            && let Some(i) = pos.and_then(|at| on(&self.view_tools.curve.pts, at))
        {
            let d = &mut self.view_tools.curve;
            d.pts[i].1 = !d.pts[i].1;
            d.current = Some(i);
        }

        // ---- The curve so far; while nothing's held, on to the pointer
        // (as the next click would make it, snapped as click placement does).
        let preview_pt = if !self.view_tools.curve.pts.is_empty()
            && !down
            && over.is_none()
            && let Some(at) = hover
        {
            let raw = self.view.to_design(rect, at);
            let own: Vec<P> = self.view_tools.curve.pts.iter().map(|p| p.0).collect();
            Some(self.snap_point(raw, own.last().copied(), shift, &own))
        } else {
            None
        };
        let d = &self.view_tools.curve;
        let dragging = d.grab.is_some_and(|g| g.2);
        let mut shown = d.pts.clone();
        if let Some(q) = preview_pt {
            shown.push((q, alt));
        }
        if shown.len() >= 2 {
            let line = trace(&bezier::curvature_spline(&shown, false), to);
            painter.add(egui::Shape::line(line, Stroke::new(1.0, BLUE)));
        }
        for (k, &(p, corner)) in d.pts.iter().enumerate() {
            let c = to(p);
            let fill = if d.current == Some(k) {
                BLUE
            } else {
                Color32::WHITE
            };
            // Round for a smooth point, square for a corner.
            if corner {
                let r = Rect::from_center_size(c, egui::Vec2::splat(6.0));
                painter.rect_filled(r, 0.0, fill);
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
            } else {
                painter.circle_filled(c, 3.0, fill);
                painter.circle_stroke(c, 3.0, Stroke::new(1.0, BLUE));
            }
        }
        self.want_cursor(Glyph::Pen(match over {
            Some(_) if alt => "^",
            Some(0) if closable(&d.pts) && !dragging => "o",
            _ => "~",
        }));
        self.hud(
            painter,
            rect,
            if d.pts.is_empty() {
                "Click points: the curve runs through them · Alt-click for a corner"
            } else {
                "Click for the next point (Alt-click: a corner, Shift: 45° steps) · drag a point to move it · double-click one to turn it between smooth and corner · click the first to close · Enter ends the line"
            },
        );
    }

    /// Enter and Escape end the line being drawn, keeping it; Backspace
    /// takes out the point last touched.
    pub fn curvature_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.tool != Tool::Curvature || ctx.egui_wants_keyboard_input() {
            return false;
        }
        if self.view_tools.curve.pts.is_empty() {
            return self.curvature_edit_keys(ctx);
        }
        let (end, back) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::Enter)
                    || i.consume_key(egui::Modifiers::NONE, Key::Escape),
                i.consume_key(egui::Modifiers::NONE, Key::Backspace)
                    || i.consume_key(egui::Modifiers::NONE, Key::Delete),
            )
        });
        if end {
            self.finish_curvature(false);
        }
        if back {
            let d = &mut self.view_tools.curve;
            let k = d
                .current
                .filter(|&k| k < d.pts.len())
                .unwrap_or(d.pts.len() - 1);
            d.pts.remove(k);
            d.current = None;
            d.grab = None;
        }
        end || back
    }

    /// The Curvature tool on the selected object's path, while no path is
    /// being drawn: its input, and the path with its points. False when
    /// there's no such path, or at a press that's off it and starts a new
    /// one: the tool then draws.
    fn curvature_edit(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        painter: &egui::Painter,
        rect: Rect,
    ) -> bool {
        let (pressed, down, alt, shift, press_pos, pos, now) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers.alt,
                // Shift: the new point straight on from the last, in 45°
                // steps (as with the Pen).
                i.modifiers.shift,
                i.pointer.press_origin(),
                i.pointer.interact_pos(),
                i.time,
            )
        });
        let tol = f64::from(REACH) * 10.0 / self.view.scale as f64;
        // ---- A point held: it follows the pointer, and is kept when let go.
        if let Some(h) = &self.view_tools.curve.held {
            if down {
                let (s, k) = h.at;
                if let Some(at) = pos
                    && (h.moved || (at - h.from).length() >= DRAG)
                {
                    let others: Vec<P> = h.path[s]
                        .anchors
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != k)
                        .map(|(_, a)| a.p)
                        .collect();
                    let q = self.snap_point(self.view.to_design(rect, at), None, false, &others);
                    if let Some(h) = &mut self.view_tools.curve.held {
                        h.moved = true;
                        h.shown = h.path.clone();
                        bezier::curvature_move(&mut h.shown[s], k, q);
                    }
                    ui.ctx().request_repaint();
                }
                if let Some(h) = &self.view_tools.curve.held {
                    self.draw_curvature_path(painter, rect, &h.shown, Some(h.at));
                }
                self.want_cursor(Glyph::Pen("~"));
                return true;
            }
            if let Some(h) = self.view_tools.curve.held.take()
                && (h.moved || h.added)
                && self.doc.rev() == h.rev
                && self.sel_index().is_some_and(|i| self.doc.shapes[i].uid == h.uid)
            {
                let what = if h.added { tr("Added a point.") } else { tr("Moved points.") };
                self.path_edit.selected = vec![h.at];
                self.commit_path(h.shown, what);
            }
        }
        let Some(i) = self.sel_index() else {
            return false;
        };
        // (Text is edited as text; Create Outlines makes paths of it.)
        if self.doc.lettering(i).is_some() {
            return false;
        }
        let Some(path) = self.editable_path() else {
            return false;
        };
        // (With no outline of its own to edit, there's nothing of it here.)
        if self.path_edit.line_only {
            return false;
        }
        // A fill's direction line is edited as its outline is, but stays
        // open. The connection the thread is sewn to it by (the last of
        // the subpaths) is the Direct Selection tool's to move, not this
        // tool's: `mine` is the path without it.
        let line_at = match self.path_edit.line {
            LineSlot::At(n) => Some(n),
            _ => None,
        };
        let mine = &path[..self.curvature_own(&path)];
        let uid = self.doc.shapes[i].uid;
        let current = match self.path_edit.selected.as_slice() {
            [r] if r.0 < mine.len() => Some(*r),
            _ => None,
        };
        // The current point as an end of an open path: its subpath, whether
        // it's the start, how many points that has, and its other end.
        let end = current.and_then(|(s, k)| {
            let sp = mine.get(s)?;
            let n = sp.anchors.len();
            let start = k == 0 && n > 1;
            let other = if start { sp.anchors.last() } else { sp.anchors.first() }?.p;
            bezier::open_end(sp, k).then_some((s, start, n, other))
        });
        let view = self.view;
        let design = |at: Pos2| view.to_design(rect, at);
        let over = pos
            .filter(|_| resp.hovered())
            .map(|at| (at, bezier::hit_anchor(mine, design(at), tol)));
        let closes =
            |q: P| end.filter(|e| !alt && line_at != Some(e.0) && e.2 >= 3 && e.3.dist(q) <= tol);

        // ---- Double-click a point: a corner, or smooth again. (Not the
        // double-click that closed the shape.)
        let just_closed = |at: Pos2| {
            self.view_tools
                .curve
                .closed_at
                .is_some_and(|(p, until)| now < until && (p - at).length() <= 2.0 * REACH)
        };
        if resp.double_clicked()
            && !alt
            && let Some((at, Some(r))) = over
            && !just_closed(at)
        {
            self.path_edit.selected = vec![r];
            self.curvature_toggle(r);
            return true;
        }

        // ---- Press. (Not while Space pans the view, nor as the rest of
        // the double-click that closed a shape.)
        let panning = !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_down(Key::Space));
        let mut used = false;
        if pressed
            && resp.hovered()
            && !panning
            && let Some(at) = press_pos.or(pos)
            && !just_closed(at)
        {
            let q = design(at);
            if let Some((s, start, n, _)) = closes(q) {
                // The other end of the path going on: it's closed.
                let how = self.curvature_end_curve(uid, s, start, n);
                let mut p = (*path).clone();
                bezier::curvature_close(&mut p[s], start, how);
                self.view_tools.curve.went_on = None;
                self.path_edit.selected.clear();
                self.commit_path(p, tr("Closed the path."));
                used = true;
            } else if let Some((s, k)) = bezier::hit_anchor(mine, q, tol) {
                self.path_edit.selected = vec![(s, k)];
                // (Alt-click an end of an open path: it's the current
                // point, as it is, for the path to go on from.)
                if alt && !bezier::open_end(&path[s], k) {
                    self.curvature_toggle((s, k));
                } else if !alt {
                    self.view_tools.curve.held = Some(Held {
                        path: (*path).clone(),
                        at: (s, k),
                        from: at,
                        moved: false,
                        added: false,
                        uid,
                        rev: self.doc.rev(),
                        shown: (*path).clone(),
                    });
                }
                used = true;
            } else if let Some((s, start, n, _)) = end {
                // On from the end that's current.
                let sp = &path[s];
                let own: Vec<P> = sp.anchors.iter().map(|a| a.p).collect();
                let from = if start { own.first() } else { own.last() }.copied();
                let q = self.snap_point(q, from, shift, &own);
                let how = self.curvature_end_curve(uid, s, start, n);
                let mut p = (*path).clone();
                bezier::curvature_extend(&mut p[s], start, q, how, alt);
                self.view_tools.curve.went_on = Some(Placed {
                    uid,
                    sub: s,
                    start,
                    anchors: n + 1,
                    corner: alt,
                });
                self.path_edit.selected = vec![(s, if start { 0 } else { n })];
                self.commit_path(
                    p,
                    &zigzag::trn!("Extended the path ({n} point).", "Extended the path ({n} points).", n = 1),
                );
                used = true;
            } else if let Some((s, a, t)) = bezier::hit_segment(mine, q, tol) {
                // On the outline: a new point, which a drag moves at once.
                let mut p = (*path).clone();
                if let Some(k) = bezier::curvature_insert(&mut p[s], a, t) {
                    self.path_edit.selected = vec![(s, k)];
                    self.view_tools.curve.held = Some(Held {
                        path: p.clone(),
                        at: (s, k),
                        from: at,
                        moved: false,
                        added: true,
                        uid,
                        rev: self.doc.rev(),
                        shown: p,
                    });
                    used = true;
                }
            }
        }
        if pressed && !used && resp.hovered() && !panning {
            // A press off the path starts a new one.
            return false;
        }

        // ---- The path and its points: round for smooth, square for a
        // corner, the current one filled.
        let path = match &self.view_tools.curve.held {
            Some(h) => Rc::new(h.shown.clone()),
            None => match self.editable_path() {
                Some(p) => p,
                None => return used,
            },
        };
        let mine = &path[..self.curvature_own(&path)];
        let current = match self.path_edit.selected.as_slice() {
            [r] if r.0 < mine.len() => Some(*r),
            _ => None,
        };
        self.draw_curvature_path(painter, rect, &path, current);
        // (On from an end: the curve to the pointer, as a click would
        // leave it.)
        let going = current.and_then(|(s, k)| {
            let sp = mine.get(s)?;
            bezier::open_end(sp, k).then_some((s, k == 0 && sp.anchors.len() > 1, sp.anchors.len()))
        });
        let on_point = over.is_some_and(|(_, hit)| hit.is_some());
        let on_outline = !on_point
            && over.is_some_and(|(at, _)| bezier::hit_segment(mine, design(at), tol).is_some());
        if let Some((s, start, n)) = going
            && !down
            && !on_point
            && let Some((at, _)) = over
        {
            let how = self.curvature_end_curve(uid, s, start, n);
            let mut sp = path[s].clone();
            let own: Vec<P> = sp.anchors.iter().map(|a| a.p).collect();
            let from = if start { own.first() } else { own.last() }.copied();
            let q = self.snap_point(design(at), from, shift, &own);
            bezier::curvature_extend(&mut sp, start, q, how, alt);
            let k = if start { 0 } else { n - 1 };
            let c = sp.cubic(k, k + 1);
            let line: Vec<Pos2> = bezier::sample(&c, 20)
                .into_iter()
                .map(|p| view.to_screen(rect, p))
                .collect();
            painter.add(egui::Shape::line(line, Stroke::new(1.0, BLUE)));
        }
        let closing = over.is_some_and(|(at, _)| closes(design(at)).is_some());
        self.want_cursor(Glyph::Pen(match () {
            _ if closing => "o",
            _ if on_point && alt => "^",
            _ if on_point => "~",
            _ if going.is_some() => "~",
            _ if on_outline => "+",
            _ => "~",
        }));
        self.hud(
            painter,
            rect,
            if going.is_some() {
                tr("Click to go on from this end (Alt-click: a corner, Shift: 45° steps) · click the other end to close · Enter lets go of it")
            } else {
                tr("Drag a point to move it · double-click one to turn it between smooth and corner · click the outline to add a point · Backspace takes the picked one out · click away to draw")
            },
        );
        // (The path, the pointer and the hint are this path's: not also
        // those of a path about to be drawn.)
        true
    }

    /// How many of the subpaths of the path being edited are this tool's:
    /// all but the object's connection, which is the last of them.
    fn curvature_own(&self, path: &BezPath) -> usize {
        self.path_edit.route.as_ref().map_or(path.len(), |r| r.at.min(path.len()))
    }

    /// How an end of the selected path bends into the stretch that goes
    /// on from it: as this tool's own points do when it's the end the last
    /// click placed (or turned), else keeping the curve it has.
    fn curvature_end_curve(&self, uid: usize, sub: usize, start: bool, anchors: usize) -> EndCurve {
        match self.view_tools.curve.went_on {
            Some(p) if (p.uid, p.sub, p.start, p.anchors) == (uid, sub, start, anchors) => {
                if p.corner {
                    EndCurve::Corner
                } else {
                    EndCurve::Smooth
                }
            }
            _ => EndCurve::Keep,
        }
    }

    /// Turn a point of the selected path between smooth and corner. (A
    /// point with no direction to curve in stays a corner.)
    fn curvature_toggle(&mut self, (s, k): AnchorRef) {
        let Some(i) = self.sel_index() else { return };
        let uid = self.doc.shapes[i].uid;
        let Some(path) = self.editable_path() else {
            return;
        };
        let mut p = (*path).clone();
        let Some(sp) = p.get_mut(s).filter(|sp| k < sp.anchors.len()) else {
            return;
        };
        let was_smooth = bezier::curvature_is_smooth(sp, k);
        let changed = if was_smooth {
            sp.anchors[k] = Anchor::corner(sp.anchors[k].p);
            true
        } else {
            bezier::curvature_smooth(sp, k)
        };
        // An end goes on as it was last turned.
        if bezier::open_end(sp, k) {
            self.view_tools.curve.went_on = Some(Placed {
                uid,
                sub: s,
                start: k == 0 && sp.anchors.len() > 1,
                anchors: sp.anchors.len(),
                corner: was_smooth,
            });
        }
        if changed {
            let what = if was_smooth { tr("Made a corner point.") } else { tr("Made a smooth point.") };
            self.commit_path(p, what);
        }
    }

    /// A path as the Curvature tool shows it: its line, and its points
    /// (round for smooth, square for a corner, `current` filled). A fill's
    /// direction line is in its own colour, with its arrow; the object's
    /// connection isn't shown.
    fn draw_curvature_path(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        path: &BezPath,
        current: Option<AnchorRef>,
    ) {
        let view = self.view;
        let to = |p: P| view.to_screen(rect, p);
        let seen = rect.expand(4.0);
        let line_at = match self.path_edit.line {
            LineSlot::At(n) => Some(n),
            _ => None,
        };
        for (s, sp) in path.iter().enumerate().take(self.curvature_own(path)) {
            let line = trace(sp, to);
            if line.len() >= 2 && line_at == Some(s) {
                crate::app::draw_line_arrow(painter, &line, Stroke::new(2.0, LINE_COLOR));
            } else if line.len() >= 2 {
                painter.add(egui::Shape::line(line, Stroke::new(1.0, BLUE)));
            }
            for (k, a) in sp.anchors.iter().enumerate() {
                let c = to(a.p);
                if !seen.contains(c) {
                    continue;
                }
                let fill = if current == Some((s, k)) { BLUE } else { Color32::WHITE };
                if bezier::curvature_is_smooth(sp, k) {
                    painter.circle_filled(c, 3.0, fill);
                    painter.circle_stroke(c, 3.0, Stroke::new(1.0, BLUE));
                } else {
                    let r = Rect::from_center_size(c, egui::Vec2::splat(6.0));
                    painter.rect_filled(r, 0.0, fill);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
                }
            }
        }
    }

    /// The keys while a point of the selected path is the current one:
    /// Backspace takes it out, Enter and Escape let go of it.
    fn curvature_edit_keys(&mut self, ctx: &egui::Context) -> bool {
        let [(s, k)] = self.path_edit.selected[..] else {
            return false;
        };
        if self.view_tools.curve.held.is_some() || crate::stitch_bar::has_keys(ctx) {
            return false;
        }
        let (end, back) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::Enter)
                    || i.consume_key(egui::Modifiers::NONE, Key::Escape),
                i.consume_key(egui::Modifiers::NONE, Key::Backspace)
                    || i.consume_key(egui::Modifiers::NONE, Key::Delete),
            )
        });
        if back
            && let Some(path) = self.editable_path()
            && s < self.curvature_own(&path)
        {
            let mut p = (*path).clone();
            if p.get_mut(s).is_some_and(|sp| bezier::curvature_remove(sp, k)) {
                // (One point isn't a path. Without it, a direction line
                // is gone, and one after it is a place earlier.)
                if p[s].anchors.len() < 2 {
                    p.remove(s);
                    self.path_edit.line = match self.path_edit.line {
                        LineSlot::At(n) if n == s => LineSlot::Gone,
                        LineSlot::At(n) if n > s => LineSlot::At(n - 1),
                        l => l,
                    };
                    if let Some(r) = &mut self.path_edit.route
                        && r.at > s
                    {
                        r.at -= 1;
                    }
                }
                self.path_edit.selected.clear();
                self.view_tools.curve.went_on = None;
                self.commit_path(p, tr("Deleted a point."));
            }
        }
        if end {
            self.path_edit.selected.clear();
            self.view_tools.curve.went_on = None;
        }
        end || back
    }

    /// End the path being drawn: a new object (a fill if it's closed, a
    /// run if not), or nothing if there's too little of it.
    pub fn finish_curvature(&mut self, closed: bool) {
        let d = &mut self.view_tools.curve;
        let pts = std::mem::take(&mut d.pts);
        d.current = None;
        d.grab = None;
        d.held = None;
        d.went_on = None;
        d.placed = false;
        if pts.len() < if closed { 3 } else { 2 } {
            return;
        }
        let n = pts.len();
        let path = vec![bezier::curvature_spline(&pts, closed)];
        let kind = if closed { Kind::Fill } else { Kind::Run };
        let color = self.new_shape_color();
        let mut idx = 0;
        match self.structural(|d| {
            idx = d.add_drawing_path(&path, color, kind)?;
            Ok(())
        }) {
            Ok(()) => {
                self.set_selection(&[idx]);
                self.status = if closed {
                    zigzag::trn!("Drew a shape through {n} point.", "Drew a shape through {n} points.", n = n)
                } else {
                    zigzag::trn!("Drew a line through {n} point.", "Drew a line through {n} points.", n = n)
                };
            }
            Err(e) => self.status = zigzag::tr!("Couldn't add the drawing: {error}", error = format!("{e:#}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Vec2;
    use egui_kittest::Harness;
    use zigzag::svg::Geometry;

    fn studio() -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            // (Frames as they come, so two clicks can be a double-click.)
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::Backtick);
        h.run_steps(1);
        assert_eq!(h.state().tool, Tool::Curvature);
        assert_eq!(h.state().view_tools.pen_slot, Tool::Curvature);
        h
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(2);
    }

    fn with_alt(h: &mut Harness<'_, Studio>, f: impl FnOnce(&mut Harness<'_, Studio>)) {
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.run_steps(1);
        f(h);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
    }

    /// Three places on the canvas: left, up in the middle, right.
    fn three(h: &Harness<'_, Studio>) -> [Pos2; 3] {
        let c = h.state().canvas_rect.center();
        [
            c + Vec2::new(-150.0, 60.0),
            c + Vec2::new(0.0, -80.0),
            c + Vec2::new(150.0, 60.0),
        ]
    }

    #[test]
    fn clicks_draw_a_curve_through_them_and_enter_ends_the_line() {
        let mut h = studio();
        let at = three(&h);
        for p in at {
            click(&mut h, p);
        }
        assert_eq!(h.state().view_tools.curve.pts.len(), 3);
        assert!(
            h.state().doc.shapes.is_empty(),
            "the tool's, until it's ended"
        );
        h.key_press(Key::Enter);
        h.run_steps(3);
        let s = h.state();
        assert!(s.view_tools.curve.pts.is_empty());
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.undo.len(), 1, "one step");
        assert_eq!(s.doc.shapes[0].params.kind, Some(Kind::Run));
        assert!(matches!(s.doc.shapes[0].geometry, Geometry::Stroke { .. }));
        assert_eq!(s.sel_indices(), vec![0]);
        // Three points, as clicked: the middle one smooth, with the
        // handles the circle through the three gives it; each end with
        // its one handle into the curve.
        let path = s.doc.edit_path(0).unwrap();
        let a = &path[0].anchors;
        assert!(!path[0].closed);
        assert_eq!(a.len(), 3);
        for (k, p) in at.iter().enumerate() {
            let on = s.view.to_screen(s.canvas_rect, a[k].p);
            assert!((on - *p).length() < 1.0, "point {k} where it was clicked");
        }
        assert!(a[1].is_smooth());
        let want = bezier::smooth_handles(a[0].p, a[1].p, a[2].p).unwrap();
        assert!(a[1].h_in.dist(want.0) < 0.5 && a[1].h_out.dist(want.1) < 0.5);
        assert!(a[0].h_out != a[0].p && a[0].h_in == a[0].p);
        assert!(a[2].h_in != a[2].p && a[2].h_out == a[2].p);
        assert!(s.design.stitch_count() > 10, "it sews");
    }

    #[test]
    fn shift_keeps_the_next_point_at_45_degrees() {
        let mut h = studio();
        let c = h.state().canvas_rect.center();
        click(&mut h, c);
        h.run_steps(30);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
        h.run_steps(1);
        click(&mut h, c + Vec2::new(150.0, 14.0));
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(30);
        let pts = &h.state().view_tools.curve.pts;
        assert_eq!(pts.len(), 2);
        assert!((pts[1].0.y - pts[0].0.y).abs() < 1e-6, "level: {pts:?}");
    }

    #[test]
    fn clicking_the_first_point_closes_a_shape() {
        let mut h = studio();
        let at = three(&h);
        for p in at {
            click(&mut h, p);
        }
        // (Twice over: the rest of a double-click starts nothing new.)
        click(&mut h, at[0]);
        h.hover_at(at[0]);
        h.drag_at(at[0]);
        h.run_steps(1);
        h.drop_at(at[0]);
        h.run_steps(2);
        let s = h.state();
        assert!(s.view_tools.curve.pts.is_empty());
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.doc.shapes[0].params.kind, Some(Kind::Fill));
        assert!(matches!(s.doc.shapes[0].geometry, Geometry::Fill { .. }));
        let path = s.doc.edit_path(0).unwrap();
        assert!(path[0].closed);
        assert_eq!(path[0].anchors.len(), 3);
        assert!(
            path[0].anchors.iter().all(|a| a.is_smooth()),
            "smooth all round"
        );
        // Two points can't close: a click on the first is on a point, and
        // adds nothing.
        let mut h = studio();
        click(&mut h, at[0]);
        click(&mut h, at[1]);
        click(&mut h, at[0]);
        assert_eq!(h.state().view_tools.curve.pts.len(), 2);
        assert!(h.state().doc.shapes.is_empty());
    }

    #[test]
    fn corners_drags_and_backspace_shape_the_path_being_drawn() {
        let mut h = studio();
        let at = three(&h);
        click(&mut h, at[0]);
        // Alt-click: a corner from the start.
        with_alt(&mut h, |h| click(h, at[1]));
        click(&mut h, at[2]);
        let flags = |h: &Harness<'_, Studio>| -> Vec<bool> {
            h.state().view_tools.curve.pts.iter().map(|p| p.1).collect()
        };
        assert_eq!(flags(&h), [false, true, false]);
        // Alt-click it again: smooth. Double-click it: a corner again.
        with_alt(&mut h, |h| click(h, at[1]));
        assert_eq!(flags(&h), [false, false, false]);
        // (A moment later: these two clicks are the double-click.)
        h.run_steps(30);
        click(&mut h, at[1]);
        h.hover_at(at[1]);
        h.drag_at(at[1]);
        h.run_steps(1);
        h.drop_at(at[1]);
        h.run_steps(2);
        assert_eq!(flags(&h), [false, true, false]);
        assert_eq!(h.state().view_tools.curve.pts.len(), 3, "no point added");
        // Drag the middle point up: it moves, and nothing else is added.
        let to = at[1] + Vec2::new(20.0, -60.0);
        h.hover_at(at[1]);
        h.run_steps(1);
        h.drag_at(at[1]);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(at[1] + (to - at[1]) * (k as f32 / 4.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(2);
        let s = h.state();
        assert_eq!(s.view_tools.curve.pts.len(), 3);
        let moved = s.view.to_screen(s.canvas_rect, s.view_tools.curve.pts[1].0);
        assert!((moved - to).length() < 1.5, "{moved:?}");
        // Backspace: the point last touched goes (the middle one); again,
        // the last.
        h.key_press(Key::Backspace);
        h.run_steps(1);
        assert_eq!(h.state().view_tools.curve.pts.len(), 2);
        let left = h.state().view_tools.curve.pts[1].0;
        let s = h.state();
        assert!((s.view.to_screen(s.canvas_rect, left) - at[2]).length() < 1.0);
        h.key_press(Key::Backspace);
        h.run_steps(1);
        assert_eq!(h.state().view_tools.curve.pts.len(), 1);
        // One point is nothing to keep: Escape ends it, with no object.
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(h.state().view_tools.curve.pts.is_empty());
        assert!(h.state().doc.shapes.is_empty() && h.state().undo.is_empty());
        assert_eq!(
            h.state().tool,
            Tool::Curvature,
            "Escape ended the line, not the tool"
        );
    }

    #[test]
    fn another_tool_ends_the_line_keeping_it() {
        let mut h = studio();
        let at = three(&h);
        for p in at {
            click(&mut h, p);
        }
        h.key_press(Key::V);
        h.run_steps(3);
        assert_eq!(h.state().tool, Tool::Select);
        assert_eq!(h.state().doc.shapes.len(), 1);
        assert!(h.state().view_tools.curve.pts.is_empty());
    }

    #[test]
    fn a_click_elsewhere_right_after_closing_starts_the_next_shape() {
        let mut h = studio();
        let at = three(&h);
        for p in at {
            click(&mut h, p);
        }
        click(&mut h, at[0]);
        assert_eq!(h.state().doc.shapes.len(), 1);
        // At once, well away from where it closed: a first point.
        let away = at[0] + Vec2::new(-80.0, 120.0);
        h.hover_at(away);
        h.drag_at(away);
        h.run_steps(1);
        h.drop_at(away);
        h.run_steps(2);
        assert_eq!(h.state().view_tools.curve.pts.len(), 1);
        // Space held (to pan): a press places nothing.
        h.key_down(Key::Space);
        h.run_steps(1);
        click(&mut h, at[1]);
        h.key_up(Key::Space);
        h.run_steps(1);
        assert_eq!(h.state().view_tools.curve.pts.len(), 1);
    }

    /// A line through [`three`], ended and selected: what the tool edits.
    fn line(h: &mut Harness<'_, Studio>) -> [Pos2; 3] {
        let at = three(h);
        for p in at {
            click(h, p);
        }
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().doc.shapes.len(), 1);
        at
    }

    fn anchors(h: &Harness<'_, Studio>) -> Vec<Anchor> {
        h.state().doc.edit_path(0).unwrap()[0].anchors.clone()
    }

    fn on_screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        h.state().view.to_screen(h.state().canvas_rect, p)
    }

    fn drag(h: &mut Harness<'_, Studio>, from: Pos2, to: Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(from + (to - from) * (k as f32 / 4.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(3);
    }

    #[test]
    fn a_drawn_paths_point_is_dragged_and_only_the_stretches_at_it_move() {
        let mut h = studio();
        let at = line(&mut h);
        let was = anchors(&h);
        let steps = h.state().undo.len();
        // A click picks the point, and changes nothing.
        click(&mut h, at[1]);
        assert_eq!(h.state().path_edit.selected, vec![(0, 1)]);
        assert_eq!(h.state().undo.len(), steps);
        assert!(h.state().view_tools.curve.pts.is_empty(), "no new path");
        // Dragged: it's where it was let go, still smooth; the ends stay.
        let to = at[1] + Vec2::new(30.0, -50.0);
        h.run_steps(30);
        drag(&mut h, at[1], to);
        let now = anchors(&h);
        assert_eq!(h.state().undo.len(), steps + 1, "one step");
        assert_eq!(now.len(), 3);
        assert!((on_screen(&h, now[1].p) - to).length() < 1.5);
        assert!(now[1].is_smooth());
        assert!(now[0].p.dist(was[0].p) < 0.01 && now[2].p.dist(was[2].p) < 0.01);
        assert!(h.state().design.stitch_count() > 10, "and it's sewn again");
    }

    #[test]
    fn a_double_click_turns_a_point_of_a_path_between_smooth_and_corner() {
        let mut h = studio();
        let at = line(&mut h);
        let double = |h: &mut Harness<'_, Studio>| {
            h.run_steps(30);
            click(h, at[1]);
            click(h, at[1]);
        };
        double(&mut h);
        let a = anchors(&h);
        assert!(!a[1].has_handles(), "a corner: no handles");
        assert_eq!(a.len(), 3);
        assert!(h.state().status.contains("corner"), "{}", h.state().status);
        // Again: smooth, by the circle through it and its neighbours.
        double(&mut h);
        let a = anchors(&h);
        let want = bezier::smooth_handles(a[0].p, a[1].p, a[2].p).unwrap();
        assert!(a[1].h_in.dist(want.0) < 0.5 && a[1].h_out.dist(want.1) < 0.5);
        // Alt-click does the same.
        h.run_steps(30);
        with_alt(&mut h, |h| click(h, at[1]));
        assert!(!anchors(&h)[1].has_handles());
    }

    #[test]
    fn a_click_on_the_outline_adds_a_point_and_backspace_takes_one_out() {
        let mut h = studio();
        line(&mut h);
        let was = h.state().doc.edit_path(0).unwrap()[0].clone();
        let mid = bezier::cubic_at(&was.cubic(0, 1), 0.5);
        let spot = on_screen(&h, mid);
        click(&mut h, spot);
        let now = h.state().doc.edit_path(0).unwrap()[0].clone();
        assert_eq!(now.anchors.len(), 4);
        assert!((on_screen(&h, now.anchors[1].p) - spot).length() < 1.5);
        assert_eq!(h.state().path_edit.selected, vec![(0, 1)]);
        // The curve is where it was.
        for t in [0.2, 0.5, 0.8] {
            let p = bezier::cubic_at(&was.cubic(1, 2), t);
            assert!(bezier::hit_segment(&vec![now.clone()], p, 0.05).is_some());
        }
        // Backspace: the picked point goes, and the curve follows the
        // three that are left, as the tool draws through them.
        h.key_press(Key::Backspace);
        h.run_steps(3);
        let left = anchors(&h);
        assert_eq!(left.len(), 3);
        let pts: Vec<(P, bool)> = left.iter().map(|a| (a.p, false)).collect();
        let drawn = bezier::curvature_spline(&pts, false);
        for (a, b) in left.iter().zip(&drawn.anchors) {
            assert!(a.h_in.dist(b.h_in) < 0.5 && a.h_out.dist(b.h_out) < 0.5);
        }
        assert!(h.state().path_edit.selected.is_empty());
    }

    #[test]
    fn a_path_goes_on_from_its_end_and_closes_on_the_other() {
        let mut h = studio();
        let at = line(&mut h);
        let steps = h.state().undo.len();
        // The end, picked; then a click away goes on from it.
        click(&mut h, at[2]);
        assert_eq!(h.state().path_edit.selected, vec![(0, 2)]);
        let next = at[2] + Vec2::new(40.0, 120.0);
        h.run_steps(30);
        click(&mut h, next);
        let a = anchors(&h);
        assert_eq!(a.len(), 4);
        assert_eq!(h.state().doc.shapes.len(), 1, "the same path, not a new one");
        assert!((on_screen(&h, a[3].p) - next).length() < 1.5);
        assert_eq!(h.state().path_edit.selected, vec![(0, 3)]);
        assert_eq!(h.state().undo.len(), steps + 1);
        // And once more: the end just placed curves through its neighbours,
        // as it would in a path drawn in one go.
        let last = next + Vec2::new(-160.0, 60.0);
        h.run_steps(30);
        click(&mut h, last);
        let a = anchors(&h);
        assert_eq!(a.len(), 5);
        let want = bezier::smooth_handles(a[2].p, a[3].p, a[4].p).unwrap();
        assert!(a[3].h_in.dist(want.0) < 0.5 && a[3].h_out.dist(want.1) < 0.5);
        // A click on the other end closes it.
        h.run_steps(30);
        click(&mut h, at[0]);
        let path = h.state().doc.edit_path(0).unwrap();
        assert!(path[0].closed);
        assert_eq!(path[0].anchors.len(), 5);
        assert!(h.state().path_edit.selected.is_empty());
    }

    #[test]
    fn a_selected_path_is_the_tools_until_a_click_away_from_it() {
        let mut h = studio();
        let at = line(&mut h);
        // Over the path with nothing held: nothing is drawn.
        h.hover_at(at[1]);
        h.run_steps(2);
        assert!(h.state().view_tools.curve.pts.is_empty());
        // A click away starts a new path, and the old one is as it was.
        h.run_steps(30);
        click(&mut h, at[1] + Vec2::new(0.0, 220.0));
        assert_eq!(h.state().view_tools.curve.pts.len(), 1);
        assert_eq!(anchors(&h).len(), 3);
    }

    #[test]
    fn escape_lets_go_of_the_end_and_a_click_away_draws_a_new_path() {
        let mut h = studio();
        let at = line(&mut h);
        click(&mut h, at[2]);
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(h.state().path_edit.selected.is_empty());
        assert_eq!(h.state().tool, Tool::Curvature);
        h.run_steps(30);
        click(&mut h, at[2] + Vec2::new(60.0, 140.0));
        assert_eq!(anchors(&h).len(), 3, "the path is as it was");
        assert_eq!(h.state().view_tools.curve.pts.len(), 1, "a new one begun");
    }

    /// Two squares, 6 mm apart, sewn in one piece of thread; the right
    /// one selected.
    fn two_squares(h: &mut Harness<'_, Studio>) -> usize {
        use serde_json::json;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20">
            <rect id="left" x="0" y="0" width="10" height="10" fill="#aa0000"/>
            <rect id="right" x="16" y="0" width="10" height="10" fill="#aa0000"/></svg>"##;
        let s = h.state_mut();
        assert!(!s.run_tool("add_svg", &json!({ "svg": svg, "replace": true })).is_error);
        assert!(!s.run_tool("set_document", &json!({ "connect_mm": 20 })).is_error);
        s.prefs.smart_guides = false;
        s.request_fit();
        let right = s.names.iter().position(|n| n == "right").unwrap();
        s.set_selection(&[right]);
        for _ in 0..200 {
            h.run_steps(1);
            if h.state().plan_is_current() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.run_steps(3);
        assert!(h.state().plan_is_current());
        right
    }

    #[test]
    fn a_fills_direction_line_is_edited_as_its_outline_is_and_stays_open() {
        use crate::path_edit::set_fill_line;
        let mut h = studio();
        let i = two_squares(&mut h);
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let (c, w) = (b.center(), b.width());
        let at = [P::new(c.x - 0.3 * w, c.y), P::new(c.x, c.y - 0.2 * w), P::new(c.x + 0.3 * w, c.y)];
        let line = bezier::curvature_spline(&at.map(|p| (p, false)), false);
        h.state_mut()
            .structural(|d| {
                d.shapes[i].params.kind = Some(Kind::Fill);
                set_fill_line(&mut d.shapes[i], Some(&line));
                Ok(())
            })
            .unwrap();
        h.run_steps(3);
        let line_of = |h: &Harness<'_, Studio>| zigzag::design::fill_line_path(&h.state().doc.shapes[i]);
        let outline = h.state().doc.edit_path(i).unwrap();
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(h.state().path_edit.line, LineSlot::At(1), "after the outline");
        assert_eq!(p[1].anchors.len(), 3);

        // Its middle point dragged: the line's, and the outline is as it was.
        let to = at[1] + P::new(0.0, -0.2 * w);
        let (from, onto) = (on_screen(&h, at[1]), on_screen(&h, to));
        drag(&mut h, from, onto);
        let now = line_of(&h).expect("still a line");
        assert!(now.anchors[1].p.dist(to) < 0.02 * w, "{:?}", now.anchors[1].p);
        assert_eq!(h.state().doc.edit_path(i).unwrap(), outline);

        // An end picked, then the other clicked: an outline would close;
        // a line never does.
        h.run_steps(30);
        let end = on_screen(&h, at[2]);
        click(&mut h, end);
        h.run_steps(30);
        let start = on_screen(&h, at[0]);
        click(&mut h, start);
        let now = line_of(&h).expect("still a line");
        assert!(!now.closed);
        assert_eq!(now.anchors.len(), 3);

        // A point taken out leaves two, straight across: that's the
        // fill's angle, and no line.
        h.key_press(Key::Backspace);
        h.run_steps(3);
        assert!(line_of(&h).is_none(), "two points straight across are an angle");
        assert_eq!(h.state().doc.edit_path(i).unwrap(), outline);
        // A curve between two, and one of them taken out: one point isn't
        // a line either, and the outline is still all there.
        let mut curve = bezier::curvature_spline(&[(at[0], false), (at[2], false)], false);
        curve.anchors[0].h_out = at[1];
        h.state_mut()
            .structural(|d| {
                set_fill_line(&mut d.shapes[i], Some(&curve));
                Ok(())
            })
            .unwrap();
        h.run_steps(3);
        assert_eq!(line_of(&h).map(|l| l.anchors.len()), Some(2));
        h.run_steps(30);
        let end = on_screen(&h, at[2]);
        click(&mut h, end);
        assert_eq!(h.state().path_edit.selected, vec![(1, 1)]);
        h.key_press(Key::Backspace);
        h.run_steps(3);
        assert!(line_of(&h).is_none(), "one point isn't a line");
        assert_eq!(h.state().path_edit.line, LineSlot::None);
        assert_eq!(h.state().doc.edit_path(i).unwrap(), outline);
        assert_eq!(h.state().doc.shapes.len(), 2);
    }

    #[test]
    fn the_connection_to_the_selected_object_is_not_the_curvature_tools() {
        let mut h = studio();
        let i = two_squares(&mut h);
        assert_eq!(h.state().design.bridges.len(), 1);
        let (a, b) = h.state().design.bridges[0];
        let path = h.state_mut().editable_path().unwrap();
        let slot = h.state().path_edit.route.clone().expect("the connection, in its path");
        assert_eq!(path.len(), slot.at + 1);
        let undo = h.state().undo.len();
        // A press on the middle of it adds no point to it: it's a click
        // away from the outline, and begins a new path.
        let mid = on_screen(&h, a.lerp(b, 0.5));
        click(&mut h, mid);
        assert!(h.state().doc.shapes[i].params.via.is_none());
        assert_eq!(h.state().undo.len(), undo);
        assert_eq!(h.state().view_tools.curve.pts.len(), 1, "a new path begun");
        h.key_press(Key::Escape);
        h.run_steps(3);
        // The outline is still the tool's, with the connection beside it.
        h.state_mut().set_selection(&[i]);
        h.run_steps(3);
        let outline = h.state().doc.edit_path(i).unwrap();
        let corner = outline[0].anchors[0].p;
        let to = corner + P::new(-1.0, -2.0);
        let (from, onto) = (on_screen(&h, corner), on_screen(&h, to));
        h.run_steps(30);
        drag(&mut h, from, onto);
        let now = h.state().doc.edit_path(i).unwrap();
        assert!(now[0].anchors.iter().any(|q| q.p.dist(to) < 0.3), "{:?}", now[0].anchors);
        assert!(h.state().doc.shapes[i].params.via.is_none());
    }
}
