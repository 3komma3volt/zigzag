//! What the pen tool keeps between frames (moved from the studio's
//! `pen.rs`).

use crate::bezier::AnchorRef;
use crate::editor::Editor;
use crate::editor::overlay::Overlay;
use crate::editor::workspace::Workspace;
use crate::i18n::tr;
use crate::{tr, trn};
use epaint::{Color32, Shape, Stroke, StrokeKind};
use epaint::emath::{Pos2, Rect, Vec2};
use crate::bezier::{self, Anchor, SubPath};
use crate::geom::P;
use crate::params::Kind;
use crate::editor::tools::view_tools::PenMode;

/// What the pen's mouse press is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PenPress {
    /// A new point: dragging pulls out its handles.
    Place,
    /// On the first point: closing the path.
    Close,
    /// On the last point: click makes it a corner, drag pulls a new handle.
    Last,
    /// Option on a selected path's point: convert it.
    Convert(AnchorRef),
    /// On another open path's end: joining onto it.
    Join(crate::editor::snap::End),
    /// The path being drawn: a handle end (`smooth`: the other turns with
    /// it, as Direct Selection; else it moves alone, as Anchor Point).
    DrawnHandle { k: usize, out: bool, smooth: bool },
    /// Cmd on a point of the path being drawn: moving it.
    DrawnAnchor(usize),
    /// Option on a point of the path being drawn: pulling smooth handles.
    DrawnPull(usize),
    /// Option on a segment of the path being drawn: bending it.
    DrawnBend { a: usize, t: f64 },
    /// Option on the selected path's handle or segment (Anchor Point tool).
    Reshape,
}


/// What's under the pointer on the path being drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drawn {
    Handle(usize, bool),
    Anchor(usize),
    Segment(usize, f64),
}

/// What a click at a spot would do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    New,
    Next,
    Close,
    Last,
    /// Continue the selected path from an open end: (subpath, at its start).
    Continue(usize, bool),
    /// Join the path being drawn onto an open path's end.
    Join(crate::editor::snap::End),
    Add,
    Delete,
    Convert(AnchorRef),
}

impl Spot {
    pub fn hint(self) -> &'static str {
        match self {
            Spot::New => "*",
            Spot::Next => "",
            Spot::Close => "o",
            Spot::Last => "^",
            Spot::Continue(..) => "/",
            Spot::Join(_) => "&",
            Spot::Add => "+",
            Spot::Delete => "-",
            Spot::Convert(_) => "^",
        }
    }
}

pub const ACCENT: Color32 = Color32::from_rgb(40, 140, 255);

impl Workspace {
    pub fn pen_spot(&mut self, ed: &mut Editor, q: P, tol: f64, alt: bool) -> Spot {
        let pen = &self.view_tools.pen;
        let n = pen.len();
        let near = |p: P| (p - q).len() <= tol;
        if n >= 2 && near(pen[0].p) {
            return Spot::Close;
        }
        if n >= 1 && near(pen[n - 1].p) {
            return Spot::Last;
        }
        if n > 0 {
            // Another open path's end: join onto it (not the one being continued,
            // and never a hidden or locked object).
            let cont = self.view_tools.pen_continue.map(|(u, s, _)| (u, s));
            let end = self.snap.targets.as_ref().and_then(|t| {
                t.ends
                    .iter()
                    .filter(|e| {
                        near(e.p)
                            && cont != Some((e.uid, e.s))
                            && ed
                                .doc
                                .shapes
                                .iter()
                                .position(|x| x.uid == e.uid)
                                .is_some_and(|i| ed.free(i))
                    })
                    .min_by(|a, b| (a.p - q).len().total_cmp(&(b.p - q).len()))
                    .copied()
            });
            return match end {
                Some(e) => Spot::Join(e),
                None => Spot::Next,
            };
        }
        if let Some(path) = self.editable_path(ed) {
            for (s, sp) in path.iter().enumerate() {
                // (Not from the end of a fill's direction line or of a
                // connection: the Pen goes on from an outline.)
                if sp.closed
                    || sp.anchors.len() < 2
                    || self.path_edit.line == crate::editor::tools::path_edit::LineSlot::At(s)
                    || self.path_edit.route.as_ref().is_some_and(|r| r.at == s)
                {
                    continue;
                }
                if near(sp.anchors[0].p) && !alt {
                    return Spot::Continue(s, true);
                }
                if near(sp.anchors[sp.anchors.len() - 1].p) && !alt {
                    return Spot::Continue(s, false);
                }
            }
            if let Some(a) = bezier::hit_anchor(&path, q, tol) {
                return if alt { Spot::Convert(a) } else { Spot::Delete };
            }
            if !alt && bezier::hit_segment(&path, q, tol).is_some() {
                return Spot::Add;
            }
        }
        Spot::New
    }

    /// The handles of the path being drawn that show (and can be grabbed):
    /// the last point's, and the one leading out of the point before it;
    /// every one while Option or Cmd is held.
    pub fn drawn_handles(&self, all: bool) -> Vec<(usize, bool)> {
        let pen = &self.view_tools.pen;
        let n = pen.len();
        let mut v = Vec::new();
        for (k, a) in pen.iter().enumerate() {
            let near_end = k + 1 == n;
            if all || near_end {
                v.push((k, false));
            }
            if all || near_end || k + 2 == n {
                v.push((k, true));
            }
            let _ = a;
        }
        v.retain(|&(k, out)| {
            let a = pen[k];
            (if out { a.h_out } else { a.h_in }) != a.p
        });
        v
    }

    /// The handle, point or segment of the path being drawn under `q`.
    pub fn drawn_hit(&self, q: P, tol: f64, all: bool) -> Option<Drawn> {
        let pen = &self.view_tools.pen;
        for (k, out) in self.drawn_handles(all) {
            let h = if out { pen[k].h_out } else { pen[k].h_in };
            if (h - q).len() <= tol {
                return Some(Drawn::Handle(k, out));
            }
        }
        let path = vec![SubPath {
            anchors: pen.clone(),
            closed: false,
        }];
        if let Some((_, k)) = bezier::hit_anchor(&path, q, tol) {
            return Some(Drawn::Anchor(k));
        }
        bezier::hit_segment(&path, q, tol).map(|(_, a, t)| Drawn::Segment(a, t))
    }

    /// The Pen's bar: whether it draws a shape or line, or needle
    /// points one by one.
    pub fn pen_bar(&self) -> crate::editor::bars::Bar {
        use crate::editor::icon::Icon;
        use crate::editor::tools::view_tools::PenMode;
        let option = |icon, name: &str| crate::editor::bars::IconOption { icon, name: name.into(), tip: None };
        crate::editor::bars::Bar {
            id: "pen",
            items: vec![crate::editor::bars::Item::Icons {
                id: "mode",
                options: vec![
                    option(Icon::PenPath, tr("Shape or Line")),
                    option(Icon::NeedlePoints, tr("Manual Stitches")),
                    option(Icon::PenPath, tr("Satin")),
                ],
                chosen: match self.view_tools.pen_mode { PenMode::Shape=>0, PenMode::Manual=>1, PenMode::Satin=>2 },
            }],
        }
    }

    pub fn set_pen_option(&mut self, change: &crate::editor::bars::Change) {
        use crate::editor::tools::view_tools::PenMode;
        if let crate::editor::bars::Change::Choose("mode", k) = *change {
            self.view_tools.pen_mode = match k {0=>PenMode::Shape,1=>PenMode::Manual,_=>PenMode::Satin};
        }
    }

    /// Canvas input and drawing for the Pen.
    pub fn pen_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        self.want_cursor(crate::editor::cursor::Glyph::Pen(""));
        self.snap_targets(ed, None, false);
        // The path being drawn is a target too (line up with its points).
        let own: Vec<P> = self.view_tools.pen.iter().map(|a| a.p).collect();
        let tol = self.tol(f64::from(self.grab_radius(6.0)));
        let manual = self.view_tools.pen_mode == PenMode::Manual;
        let (pressed, down, released, alt, cmd, shift, space, press_pos, pos) = (
            input.primary_pressed(),
            input.primary_down(),
            input.primary_released(),
            input.mods.alt,
            input.mods.command,
            input.mods.shift,
            input.space_held,
            input.press_origin,
            input.interact,
        );
        let drawing = !self.view_tools.pen.is_empty();
        // Option shows the selected path's every handle (to grab one).
        self.path_edit.show_all = alt && !drawing;

        // ---- Press. (A quick tap's press and release can come in one
        // frame, its press position already gone: use where it is.)
        if pressed
            && input.hovered()
            && let Some(at) = press_pos.or(pos)
        {
            let raw = self.view.to_design(rect, at);
            let last = self.view_tools.pen.last().map(|a| a.p);
            let q = self.snap_point(raw, last, shift, &own);
            self.view_tools.pen_moved = false;
            self.view_tools.pen_pointer = Some(raw);
            self.view_tools.pen_press_at = raw;
            self.view_tools.pen_base = self.view_tools.pen.clone();
            let n = self.view_tools.pen.len();
            let first_near = n >= 2 && (self.view_tools.pen[0].p - raw).len() <= tol;
            let hit = if drawing {
                self.drawn_hit(raw, tol, alt || cmd)
            } else {
                None
            };
            let press = match (hit, cmd, alt) {
                // Cmd: Direct Selection on the path being drawn.
                (Some(Drawn::Handle(k, out)), true, _) => {
                    let smooth = self.view_tools.pen[k].is_smooth();
                    Some(PenPress::DrawnHandle { k, out, smooth })
                }
                (Some(Drawn::Anchor(k)), true, _) => Some(PenPress::DrawnAnchor(k)),
                // Option: the Anchor Point tool (closing comes first).
                _ if first_near && !cmd => None,
                (Some(Drawn::Handle(k, out)), false, true) => Some(PenPress::DrawnHandle {
                    k,
                    out,
                    smooth: false,
                }),
                (Some(Drawn::Anchor(k)), false, true) => Some(PenPress::DrawnPull(k)),
                (Some(Drawn::Segment(a, t)), false, true) => Some(PenPress::DrawnBend { a, t }),
                _ => None,
            };
            if let Some(p) = press {
                self.view_tools.pen_press = Some(p);
            } else if !drawing && alt && self.alt_reshape_begin(ed, raw, tol) {
                self.view_tools.pen_press = Some(PenPress::Reshape);
            } else {
                let spot = self.pen_spot(ed, raw, tol, alt);
                match spot {
                    Spot::Close => self.view_tools.pen_press = Some(PenPress::Close),
                    Spot::Last => self.view_tools.pen_press = Some(PenPress::Last),
                    Spot::Next if cmd => {
                        // Cmd-click away from the path ends it.
                        if n >= 2 {
                            self.finish_pen(ed, false);
                        }
                    }
                    Spot::Continue(s, at_start) => {
                        if let Some(path) = self.editable_path(ed) {
                            let sp = if at_start {
                                bezier::reversed(&path[s])
                            } else {
                                path[s].clone()
                            };
                            let uid = ed.sel_index().map(|i| ed.doc.shapes[i].uid);
                            self.view_tools.pen = sp.anchors;
                            self.view_tools.pen_continue = uid.map(|u| (u, s, at_start));
                            self.view_tools.pen_press = Some(PenPress::Last);
                        }
                    }
                    Spot::Convert(a) => self.view_tools.pen_press = Some(PenPress::Convert(a)),
                    Spot::Join(e) => {
                        self.view_tools.pen.push(Anchor::corner(e.p));
                        self.view_tools.pen_press = Some(PenPress::Join(e));
                    }
                    Spot::Add | Spot::Delete => {
                        self.pen_edits_selected(ed, raw, tol, false);
                    }
                    Spot::New | Spot::Next => {
                        self.view_tools.pen.push(Anchor::corner(q));
                        self.view_tools.pen_press = Some(PenPress::Place);
                    }
                }
            }
        }

        // ---- Drag.
        if down && let (Some(press), Some(pos)) = (self.view_tools.pen_press, pos) {
            self.repaint = true;
            let raw = self.view.to_design(rect, pos);
            let start = press_pos.unwrap_or(pos);
            if (pos - start).length() > 3.0 {
                self.view_tools.pen_moved = true;
            }
            // A handle snaps too (to other points, or level and upright from
            // its anchor), but not to the anchor it pulls out of.
            let anchor = match press {
                PenPress::Close => self.view_tools.pen.first(),
                PenPress::DrawnHandle { k, .. } | PenPress::DrawnPull(k) => {
                    self.view_tools.pen.get(k)
                }
                _ => self.view_tools.pen.last(),
            }
            .map(|a| a.p);
            let n = own.len();
            let others: Vec<P> = own
                .iter()
                .enumerate()
                .filter(|&(k, _)| k != 0 && k + 1 != n)
                .map(|(_, p)| *p)
                .collect();
            let d = if space || manual || !self.view_tools.pen_moved {
                raw
            } else {
                self.snap_point(raw, anchor, false, &others)
            };
            let prev = self.view_tools.pen_pointer.unwrap_or(raw);
            self.view_tools.pen_pointer = Some(raw);
            let moved = self.view_tools.pen_moved;
            let press_at = self.view_tools.pen_press_at;
            if press == PenPress::Reshape {
                if moved {
                    self.alt_reshape_drag(ed, raw, shift);
                }
            } else if let PenPress::DrawnBend { a, t } = press {
                if moved {
                    let mut sp = SubPath {
                        anchors: self.view_tools.pen_base.clone(),
                        closed: false,
                    };
                    bezier::bend_segment(&mut sp, a, t, raw - press_at, true);
                    self.view_tools.pen = sp.anchors;
                }
            } else {
                let pen = &mut self.view_tools.pen;
                let aim = |a: &Anchor| {
                    if shift {
                        bezier::constrain_45(a.p, d)
                    } else {
                        d
                    }
                };
                match press {
                    PenPress::DrawnAnchor(k) => {
                        if let Some(a) = pen.get_mut(k) {
                            let delta = raw - prev;
                            a.p = a.p + delta;
                            a.h_in = a.h_in + delta;
                            a.h_out = a.h_out + delta;
                        }
                    }
                    PenPress::DrawnHandle { k, out, smooth } if moved => {
                        if let Some(a) = pen.get_mut(k) {
                            let h = aim(a);
                            let other = if out { a.h_in } else { a.h_out };
                            let other = if smooth {
                                let v = h - a.p;
                                let len = (other - a.p).len();
                                if v.len() > 1e-9 {
                                    a.p - v * (len / v.len())
                                } else {
                                    other
                                }
                            } else {
                                other
                            };
                            if out {
                                (a.h_out, a.h_in) = (h, other);
                            } else {
                                (a.h_in, a.h_out) = (h, other);
                            }
                        }
                    }
                    PenPress::DrawnPull(k) if moved => {
                        if let Some(a) = pen.get_mut(k) {
                            let h = aim(a);
                            a.h_out = h;
                            a.h_in = a.p * 2.0 - h;
                        }
                    }
                    PenPress::Place if space => {
                        // Space: move the point being placed.
                        if let Some(a) = pen.last_mut() {
                            let delta = raw - prev;
                            a.p = a.p + delta;
                            a.h_in = a.h_in + delta;
                            a.h_out = a.h_out + delta;
                        }
                    }
                    PenPress::Place if moved && !manual => {
                        if let Some(a) = pen.last_mut() {
                            let h = aim(a);
                            a.h_out = h;
                            if !alt {
                                a.h_in = a.p * 2.0 - h;
                            }
                        }
                    }
                    PenPress::Close if moved && !manual => {
                        if let Some(a) = pen.first_mut() {
                            let h = aim(a);
                            a.h_in = a.p * 2.0 - h;
                            if !alt {
                                a.h_out = h;
                            }
                        }
                    }
                    PenPress::Last if moved && !manual => {
                        if let Some(a) = pen.last_mut() {
                            a.h_out = aim(a);
                        }
                    }
                    PenPress::Join(_) if moved && !manual => {
                        // Shape the curve arriving at the joint.
                        if let Some(a) = pen.last_mut() {
                            let h = aim(a);
                            a.h_in = a.p * 2.0 - h;
                        }
                    }
                    _ => {}
                }
            }
        }

        // ---- Release.
        if released && let Some(press) = self.view_tools.pen_press.take() {
            let moved = self.view_tools.pen_moved;
            match press {
                PenPress::Close => self.finish_pen(ed, true),
                PenPress::Join(e) => self.finish_join(ed, e),
                PenPress::Last if !moved => {
                    // A click on the last point: a corner from here on.
                    if let Some(a) = self.view_tools.pen.last_mut() {
                        a.h_out = a.p;
                    }
                }
                PenPress::DrawnPull(k) if !moved => {
                    // Option-click a smooth point: a corner.
                    if let Some(a) = self.view_tools.pen.get_mut(k) {
                        a.h_in = a.p;
                        a.h_out = a.p;
                    }
                }
                PenPress::DrawnHandle {
                    k,
                    out,
                    smooth: false,
                } if !moved => {
                    // Option-click a handle's end: it goes back in.
                    if let Some(a) = self.view_tools.pen.get_mut(k) {
                        if out {
                            a.h_out = a.p;
                        } else {
                            a.h_in = a.p;
                        }
                    }
                }
                PenPress::Reshape => self.alt_reshape_end(ed, moved),
                PenPress::Convert((s, k)) => {
                    if let Some(path) = self.editable_path(ed) {
                        if self.locked(&path, (s, k)) {
                            self.status = crate::editor::tools::path_edit::locked_end();
                        } else {
                            let mut path = (*path).clone();
                            if let Some(at) = path.get(s).and_then(|sp| sp.anchors.get(k)).map(|a| a.p) {
                                let end = pos.map(|p| {
                                    self.snap_point(self.view.to_design(rect, p), Some(at), false, &[])
                                });
                                let a = &mut path[s].anchors[k];
                                match end {
                                    // Option-drag: new smooth handles, pulled out.
                                    Some(h) if moved => {
                                        let h = if shift {
                                            bezier::constrain_45(a.p, h)
                                        } else {
                                            h
                                        };
                                        a.h_out = h;
                                        a.h_in = a.p * 2.0 - h;
                                    }
                                    // Option-click: smooth → corner, corner → smooth.
                                    _ if a.has_handles() => {
                                        a.h_in = a.p;
                                        a.h_out = a.p;
                                    }
                                    _ => bezier::auto_smooth(&mut path[s], k),
                                }
                                self.commit_pen_edit(ed, path, tr("Converted the point."));
                            }
                        }
                    }
                }
                _ => {}
            }
            self.view_tools.pen_moved = false;
        } else if !down && self.view_tools.pen_press.is_some() {
            // (Release missed or pointer lost: don't stay stuck in a press,
            // and drop any provisional anchor pushed by `PenPress::Join`.)
            if matches!(self.view_tools.pen_press, Some(PenPress::Join(_))) {
                self.view_tools.pen.pop();
            }
            self.view_tools.pen_press = None;
            self.view_tools.pen_moved = false;
        }

        // ---- Drawing.
        let to = |p: P| self.view.to_screen(rect, p);
        let pen = &self.view_tools.pen;
        let curve =
            |c: [P; 4]| -> Vec<Pos2> { bezier::sample(&c, 24).into_iter().map(to).collect() };
        for w in pen.windows(2) {
            overlay.add(Shape::line(
                curve([w[0].p, w[0].h_out, w[1].h_in, w[1].p]),
                Stroke::new(1.5, ACCENT),
            ));
        }
        let editing = matches!(
            self.view_tools.pen_press,
            Some(
                PenPress::DrawnHandle { .. }
                    | PenPress::DrawnAnchor(_)
                    | PenPress::DrawnPull(_)
                    | PenPress::DrawnBend { .. }
                    | PenPress::Reshape
            )
        );
        let raw_hover = input.hover_pos().map(|h| self.view.to_design(rect, h));
        // What Option or Cmd would grab, while drawing.
        let over = match raw_hover {
            Some(q) if drawing && (alt || cmd) && self.view_tools.pen_press.is_none() => {
                self.drawn_hit(q, tol, true)
            }
            _ => None,
        };
        // Where a click would land, guides showing why (not while the
        // pointer is on the path to reshape it).
        let pen = &self.view_tools.pen;
        let hover = input
            .hover_pos()
            .filter(|_| self.view_tools.pen_press.is_none() && over.is_none())
            .map(|h| {
                let last = pen.last().map(|a| a.p);
                self.snap_point(self.view.to_design(rect, h), last, shift, &own)
            });
        // The next segment, following the pointer (Illustrator's rubber band),
        // unless the pointer is on the path to reshape it.
        if let (Some(last), Some(q)) = (pen.last(), hover)
            && self.view_tools.pen_press.is_none()
            && over.is_none()
            && !(cmd && drawing)
        {
            overlay.extend(Shape::dashed_line(
                &curve([last.p, last.h_out, q, q]),
                Stroke::new(1.0, ACCENT),
                5.0,
                4.0,
            ));
        }
        // Closing preview while dragging on the first point.
        if self.view_tools.pen_press == Some(PenPress::Close)
            && let (Some(first), Some(last)) = (pen.first(), pen.last())
        {
            overlay.add(Shape::line(
                curve([last.p, last.h_out, first.h_in, first.p]),
                Stroke::new(1.5, ACCENT),
            ));
        }
        // Handles: the last point's and the one before it (every one while
        // Option or Cmd is held or one is being moved), the first while closing.
        let mut shown = self.drawn_handles(alt || cmd || editing);
        if self.view_tools.pen_press == Some(PenPress::Close) && !self.view_tools.pen.is_empty() {
            shown.push((0, false));
            shown.push((0, true));
        }
        let pen = &self.view_tools.pen;
        for (k, out) in shown {
            let Some(&a) = pen.get(k) else {
                continue;
            };
            let h = if out { a.h_out } else { a.h_in };
            if h != a.p {
                let hot = over == Some(Drawn::Handle(k, out));
                overlay.line_segment([to(a.p), to(h)], Stroke::new(1.0, ACCENT));
                overlay.circle_filled(to(h), if hot { 4.5 } else { 3.0 }, ACCENT);
            }
        }
        // The segment Option would bend, highlighted.
        if let Some(Drawn::Segment(a, _)) = over
            && a + 1 < pen.len()
        {
            overlay.add(Shape::line(
                curve([pen[a].p, pen[a].h_out, pen[a + 1].h_in, pen[a + 1].p]),
                Stroke::new(3.0, ACCENT),
            ));
        }
        // Points: hollow squares; the last one filled.
        let n = pen.len();
        for (k, a) in pen.iter().enumerate() {
            let hot = over == Some(Drawn::Anchor(k));
            let r = Rect::from_center_size(to(a.p), Vec2::splat(if hot { 8.0 } else { 6.0 }));
            if k + 1 == n || hot {
                overlay.rect_filled(r, 0.0, ACCENT);
            } else {
                overlay.rect_filled(r, 0.0, Color32::WHITE);
                overlay.rect_stroke(r, 0.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
            }
        }
        // The cursor: what a click would do (or what Option / Cmd would grab).
        if let (Some(q), None) = (raw_hover, self.view_tools.pen_press) {
            use crate::editor::cursor::Glyph;
            let glyph = match (over, cmd, alt) {
                (Some(Drawn::Handle(..) | Drawn::Anchor(_)), true, _) => Glyph::Hollow(true),
                (Some(Drawn::Handle(..) | Drawn::Anchor(_)), false, true) => Glyph::Convert,
                (Some(Drawn::Segment(..)), false, true) => Glyph::Reshape,
                _ if drawing && cmd => Glyph::Hollow(false),
                _ if !drawing && alt => match self.alt_reshape_hit(ed, q, tol) {
                    Some(true) => Glyph::Convert,
                    Some(false) => Glyph::Reshape,
                    None => Glyph::Pen(self.pen_spot(ed, hover.unwrap_or(q), tol, alt).hint()),
                },
                _ => Glyph::Pen(self.pen_spot(ed, hover.unwrap_or(q), tol, alt).hint()),
            };
            self.want_cursor(glyph);
        } else if editing {
            self.want_cursor(match self.view_tools.pen_press {
                Some(PenPress::DrawnAnchor(_)) => crate::editor::cursor::Glyph::Hollow(true),
                Some(PenPress::DrawnHandle { smooth: true, .. }) => {
                    crate::editor::cursor::Glyph::Hollow(true)
                }
                Some(PenPress::DrawnBend { .. }) | Some(PenPress::Reshape) => {
                    crate::editor::cursor::Glyph::Reshape
                }
                _ => crate::editor::cursor::Glyph::Convert,
            });
        }
    }

    pub fn commit_pen_edit(&mut self, ed: &mut Editor, path: crate::bezier::BezPath, what: &str) {
        self.commit_path(ed, path, what);
    }

    // An open path being continued is still that path, not a new satin.
    fn drawing_satin(&self) -> bool {
        self.view_tools.pen_mode == PenMode::Satin && self.view_tools.pen_continue.is_none()
    }

    /// Can ending the current path produce an object? Saving a document
    /// should leave an incomplete outline in the tool.
    pub fn can_finish_pen(&self, closed: bool) -> bool {
        let pts = &self.view_tools.pen;
        let ring = closed || self.drawing_satin();
        pts.len() >= 2 && (!ring || pts.len() >= 3 || pts.iter().any(|a| a.has_handles()))
    }

    /// End the path being drawn: a new object, or (when continuing) the
    /// selected path, extended.
    pub fn finish_pen(&mut self, ed: &mut Editor, closed: bool) {
        let satin = self.drawing_satin();
        let ready = self.can_finish_pen(closed);
        let closing = closed;
        let closed = closed || satin;
        let pts = std::mem::take(&mut self.view_tools.pen);
        self.view_tools.pen_press = None;
        let cont = self.view_tools.pen_continue.take();
        if !ready {
            if !closing {
                // Nothing worth keeping: a single click, or too few points
                // to be a satin's outline.
                return;
            }
            self.view_tools.pen = pts;
            self.view_tools.pen_continue = cont;
            return;
        }
        let n = pts.len();
        let sub = SubPath {
            anchors: pts,
            closed,
        };
        // Continuing a selected path: put the longer subpath back in place.
        if let Some((uid, s, at_start)) = cont
            && let Some(i) = ed.doc.shapes.iter().position(|x| x.uid == uid)
            && let Ok(mut path) = ed.doc.edit_path(i)
            && s < path.len()
        {
            let unchanged = !closed
                && sub.anchors
                    == if at_start {
                        bezier::reversed(&path[s]).anchors
                    } else {
                        path[s].anchors.clone()
                    };
            if unchanged {
                return;
            }
            // (Continued from its start, the line was drawn the other way.)
            let turned = at_start;
            let ring = closed.then(|| sub.clone());
            path[s] = sub;
            match self.edit(ed, |d| {
                d.set_path(i, &path)?;
                d.keep_satin_side(uid, turned, ring.as_ref())
            }) {
                Ok(()) => {
                    if let Some(i) = ed.doc.shapes.iter().position(|x| x.uid == uid) {
                        ed.set_selection(&[i]);
                    }
                    self.status = if closed {
                        tr("Closed the path.").into()
                    } else {
                        trn!("Extended the path ({n} point).", "Extended the path ({n} points).", n = n)
                    };
                }
                Err(e) => self.status = tr!("Couldn't extend the path: {error}", error = format!("{e:#}")),
            }
            return;
        }
        let kind = match (self.view_tools.pen_mode, closed) {
            (PenMode::Satin, _) => Kind::Satin,
            (PenMode::Manual, _) => Kind::Manual,
            (PenMode::Shape, true) => Kind::Fill,
            (PenMode::Shape, false) => Kind::Run,
        };
        let color = ed.new_shape_color();
        let mut idx = 0;
        let path = vec![sub];
        match self.edit(ed, |d| {
            idx = d.add_drawing_path(&path, color, kind)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[idx]);
                if satin {
                    self.satin_guides = Default::default();
                    self.request_tool(crate::editor::tool::Tool::Angle);
                }
                self.status = if closed {
                    trn!("Drew a shape ({n} point).", "Drew a shape ({n} points).", n = n)
                } else {
                    trn!("Drew a line ({n} point).", "Drew a line ({n} points).", n = n)
                };
            }
            Err(e) => self.status = tr!("Couldn't add the drawing: {error}", error = format!("{e:#}")),
        }
    }

    /// End the path being drawn by joining it onto an open path's end `e`:
    /// one path through both (one undo step). Continuing a path and joining
    /// another merges the two into the continued one.
    pub fn finish_join(&mut self, ed: &mut Editor, e: crate::editor::snap::End) {
        let drawn = std::mem::take(&mut self.view_tools.pen);
        self.view_tools.pen_press = None;
        let cont = self.view_tools.pen_continue.take();
        let Some(ti) = ed.doc.shapes.iter().position(|x| x.uid == e.uid) else {
            return;
        };
        let Ok(tpath) = ed.doc.edit_path(ti) else {
            return;
        };
        let Some(target) = tpath.get(e.s) else {
            return;
        };
        let joined = bezier::join(&drawn, target, e.at_start);
        // Which line's object keeps the joined line, and whether that line
        // now runs the other way: the one being continued, if it was taken
        // up at its start; else the one joined onto, if joined at its end.
        let (keeper, turned) = match cont {
            Some((cu, _, at_start)) => (cu, at_start),
            None => (e.uid, !e.at_start),
        };
        let n = joined.anchors.len();
        let mut keep_uid = e.uid;
        let result = self.edit(ed, |d| {
            let Some(ti) = d.shapes.iter().position(|x| x.uid == e.uid) else {
                anyhow::bail!("the target path is gone");
            };
            match cont {
                // Continuing a path: the joined line replaces it, and the
                // path joined onto leaves its object.
                Some((cu, cs, _)) => {
                    keep_uid = cu;
                    let Some(ci) = d.shapes.iter().position(|x| x.uid == cu) else {
                        anyhow::bail!("the continued path is gone");
                    };
                    let mut cpath = d.edit_path(ci)?;
                    if cs >= cpath.len() {
                        anyhow::bail!("the continued subpath is gone");
                    }
                    cpath[cs] = joined.clone();
                    if cu == e.uid {
                        if e.s != cs && e.s < cpath.len() {
                            cpath.remove(e.s);
                        }
                        d.set_path(ci, &cpath)?;
                    } else {
                        d.set_path(ci, &cpath)?;
                        let Some(ti) = d.shapes.iter().position(|x| x.uid == e.uid) else {
                            anyhow::bail!("the target path is gone");
                        };
                        let mut tpath = d.edit_path(ti)?;
                        if e.s < tpath.len() {
                            tpath.remove(e.s);
                        }
                        if tpath.is_empty() {
                            d.delete(ti)?;
                        } else {
                            d.set_path(ti, &tpath)?;
                        }
                    }
                }
                // A new line joins onto the path it ends on.
                None => {
                    let mut tpath = d.edit_path(ti)?;
                    if e.s >= tpath.len() {
                        anyhow::bail!("the target subpath is gone");
                    }
                    tpath[e.s] = joined.clone();
                    d.set_path(ti, &tpath)?;
                }
            }
            d.keep_satin_side(keeper, turned, None)
        });
        match result {
            Ok(()) => {
                if let Some(i) = ed.doc.shapes.iter().position(|x| x.uid == keep_uid) {
                    ed.set_selection(&[i]);
                }
                self.status = trn!("Joined the paths ({n} point).", "Joined the paths ({n} points).", n = n);
            }
            Err(e) => self.status = tr!("Couldn't join the paths: {error}", error = format!("{e:#}")),
        }
    }
}
