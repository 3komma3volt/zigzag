//! What the path tools tool keeps between frames (moved from the studio's
//! `path_tools.rs`).

use crate::geom::P;
use crate::pathtools::End;
use crate::editor::Editor;
use crate::editor::overlay::Overlay;
use crate::editor::workspace::Workspace;
use crate::i18n::tr;
use crate::{tr, trn};
use epaint::{Color32, Shape, Stroke};
use epaint::emath::{Pos2, Rect};
use crate::bezier::{self, BezPath};
use crate::document::{CleanUp, CleanUpReport, Document};
use crate::pathtools::self;
use crate::editor::tool::Tool;

/// A drag with one of the tools.
#[derive(Default)]
pub struct Gesture {
    /// Where the pointer went (design units).
    pub trail: Vec<P>,
    /// Join: the open ends it could join (object uid, end, where).
    pub ends: Vec<(usize, End, P)>,
}


/// Smooth's reach either side of the drag (screen points), as VectorCraft's.
pub const SMOOTH_REACH: f64 = 12.0;

/// How far (screen points) the Smooth tool's curves may stray from the path
/// at Smoothness `s` (0–100): 1 pt … 16 pt, 4 pt in the middle
/// (VectorCraft's fixed 2.5 pt is about 33).
pub fn smooth_fidelity(s: f64) -> f64 {
    16f64.powf(s.clamp(0.0, 100.0) / 100.0)
}
/// Half the Path Eraser's width (screen points).
pub const ERASE_REACH: f64 = 5.0;
/// How near the scrub an end must be for Join, and how near two ends must
/// be to merge into one point (screen points).
pub const JOIN_REACH: f64 = 16.0;
pub const JOIN_MERGE: f64 = 4.0;

/// Distance from `q` to the polyline `trail`.
pub fn trail_dist(trail: &[P], q: P) -> f64 {
    match trail {
        [] => f64::INFINITY,
        [a] => a.dist(q),
        _ => trail
            .windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                let l2 = d.dot(d);
                let t = if l2 > 1e-12 {
                    ((q - w[0]).dot(d) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (w[0] + d * t).dist(q)
            })
            .fold(f64::INFINITY, f64::min),
    }
}

/// A test for "within `r` of the trail", quick to say no far from it.
pub fn near_trail(trail: &[P], r: f64) -> impl Fn(P) -> bool + '_ {
    let mut b = crate::geom::Bounds::empty();
    trail.iter().for_each(|&p| b.add(p));
    move |q: P| {
        q.x >= b.min.x - r
            && q.x <= b.max.x + r
            && q.y >= b.min.y - r
            && q.y <= b.max.y + r
            && trail_dist(trail, q) <= r
    }
}

/// The Simplify window: VectorCraft's slider strip (0: fewest points … 100:
/// closest to the original), previewing on the canvas.
#[derive(Clone)]
pub struct SimplifyDialog {
    pub level: f64,
    pub auto: bool,
    /// Auto-Simplify's level for the selection's size.
    pub auto_level: f64,
    pub base: Document,
    pub indices: Vec<usize>,
    pub shown: Option<f64>,
    pub before: usize,
    pub after: usize,
}

/// The Clean Up window: what to take out, and how much of each there is.
#[derive(Clone)]
pub struct CleanUpDialog {
    pub opt: CleanUp,
    pub found: Option<(CleanUp, CleanUpReport)>,
}

pub fn points(doc: &Document, indices: &[usize]) -> usize {
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_uids = std::collections::HashSet::new();
    indices
        .iter()
        .filter(|&&i| {
            doc.shapes.get(i).is_some_and(|s| {
                if s.id.is_empty() {
                    seen_uids.insert(s.uid)
                } else {
                    seen_ids.insert(s.id.clone())
                }
            })
        })
        .filter_map(|&i| doc.edit_path(i).ok())
        .map(|p| p.iter().map(|sp| sp.anchors.len()).sum::<usize>())
        .sum()
}

impl Workspace {
    /// Canvas input and drawing for Smooth, Path Eraser and Join.
    pub fn cleanup_canvas(
        &mut self,
        ed: &mut Editor,
        input: &crate::editor::input::CanvasInput,
        overlay: &mut Overlay,
        rect: Rect,
    ) {
        let px = self.view.scale as f64 / 10.0; // screen points per design unit
        let tool = self.tool;
        let reach = match tool {
            Tool::Smooth => SMOOTH_REACH,
            Tool::PathEraser => ERASE_REACH,
            _ => JOIN_REACH,
        };
        match tool {
            Tool::Join => {
                self.want_cursor(crate::editor::cursor::Glyph::Cross(Some(crate::editor::icon::Icon::Join)))
            }
            _ => self.want_cursor(crate::editor::cursor::Glyph::Brush(reach as f32)),
        }
        let accent = Color32::from_rgb(40, 140, 255);
        // The selected paths' outlines, to see what the tool works on.
        let sel = ed.sel_indices();
        for &i in sel.iter().take(64) {
            if let Some(path) = self.outline_of(ed, i) {
                draw_path(overlay, &path, |q| self.view.to_screen(rect, q), accent);
            }
        }
        if input.drag_started_by(crate::editor::input::Button::Primary)
            && let Some(at) = input.press_origin
        {
            let q = self.view.to_design(rect, at);
            // Nothing selected: Smooth and the Eraser take the path pressed on.
            if sel.is_empty()
                && tool != Tool::Join
                && let Some(i) = ed.pick(q, reach / px)
            {
                ed.set_selection(&[i]);
            }
            self.gesture = Gesture {
                trail: vec![q],
                ends: if tool == Tool::Join {
                    self.joinable_ends(ed)
                } else {
                    Vec::new()
                },
            };
        }
        if !self.gesture.trail.is_empty()
            && let Some(pos) = input.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            if self
                .gesture
                .trail
                .last()
                .is_none_or(|l| l.dist(q) * px >= 1.5)
            {
                self.gesture.trail.push(q);
            }
            self.repaint = true;
        }
        // The drag so far: the brush's swath, or Join's scrub and the ends it reaches.
        if self.gesture.trail.len() > 1 {
            let pts: Vec<Pos2> = self
                .gesture
                .trail
                .iter()
                .map(|&p| self.view.to_screen(rect, p))
                .collect();
            if tool == Tool::Join {
                overlay.add(Shape::line(pts, Stroke::new(1.5, accent)));
                for (_, _, at) in self.join_pick(reach / px) {
                    overlay.circle(
                        self.view.to_screen(rect, at),
                        6.0,
                        accent.gamma_multiply(0.35),
                        Stroke::new(1.5, accent),
                    );
                }
            } else {
                let tint = if tool == Tool::PathEraser {
                    Color32::from_rgb(230, 80, 70)
                } else {
                    accent
                };
                overlay.add(Shape::line(
                    pts,
                    Stroke::new(reach as f32 * 2.0, tint.gamma_multiply(0.22)),
                ));
            }
        }
        if input.drag_stopped() {
            let g = std::mem::take(&mut self.gesture);
            match tool {
                Tool::Join => self.finish_scrub_join(ed, &g, px),
                _ => self.finish_brushing(ed, tool, &g.trail, px),
            }
        } else if !input.dragged_by(crate::editor::input::Button::Primary) {
            self.gesture.trail.clear();
            self.gesture.ends.clear();
        }
        let msg = match tool {
            Tool::Smooth => {
                tr("Drag along a selected path to smooth it: fewer points, smoother curves · drag again for more")
            }
            Tool::PathEraser => tr("Drag across a selected path to erase that part of it"),
            _ => {
                tr("Scrub between two open ends to join them (selected paths, or any) · an open path's own ends close it")
            }
        };
        self.hint(msg);
    }

    /// Smooth's bar: how smooth.
    pub fn smooth_bar(&self) -> crate::editor::bars::Bar {
        crate::editor::bars::Bar {
            id: "smooth",
            items: vec![crate::editor::bars::Item::Slider {
                id: "smoothness",
                label: tr("Smoothness").into(),
                value: self.brush.smooth_tool,
                home: crate::editor::tools::brush::SMOOTHNESS,
                range: (0.0, 100.0),
                tip: tr(
                    "How far a stroke may move the path to smooth it: right for smoother, left to stay closer",
                )
                .into(),
            }],
        }
    }

    pub fn set_smooth_option(&mut self, change: &crate::editor::bars::Change) {
        if let crate::editor::bars::Change::Set("smoothness", v) = *change
            && v.is_finite()
        {
            self.brush.smooth_tool = v.clamp(0.0, 100.0);
        }
    }

    /// Smooth or erase the selected paths along `trail`.
    pub fn finish_brushing(&mut self, ed: &mut Editor, tool: Tool, trail: &[P], px: f64) {
        let idx: Vec<usize> = ed.sel_indices().into_iter().filter(|&i| ed.free(i)).collect();
        if idx.is_empty() {
            self.status = tr("Select a path first (or start the drag on one).").into();
            return;
        }
        let mut uids: Vec<usize> = idx.iter().map(|&i| ed.doc.shapes[i].uid).collect();
        let was_modified = ed.modified;
        let mut result = (0, 0);
        let r = match tool {
            Tool::Smooth => {
                let near = near_trail(trail, SMOOTH_REACH / px);
                let tol = smooth_fidelity(self.brush.smooth_tool) / px;
                self.structural_keeping_redo(ed, |d| {
                    result = d.edit_paths_with(&idx, |p| pathtools::smooth_near(p, &near, tol))?;
                    Ok(())
                })
            }
            _ => {
                let near = near_trail(trail, ERASE_REACH / px);
                let min_len = 2.0 / px;
                self.structural_keeping_redo(ed, |d| {
                    let band = crate::boolean::brush_area(trail, 2.0 * ERASE_REACH / px);
                    let erased = d.erase_paths_in(&idx, &band, &near, min_len)?;
                    result = (erased.changed, erased.gone);
                    uids = erased.objects.iter().map(|&i| d.shapes[i].uid).collect();
                    Ok(())
                })
            }
        };
        match r {
            Ok((redo, cleared)) if result == (0, 0) => {
                ed.undo.pop();
                ed.redo = redo;
                ed.redo_cleared = cleared;
                ed.modified = was_modified;
                self.status = if tool == Tool::Smooth {
                    tr("Already smooth there.").into()
                } else {
                    tr("Nothing of the selected paths under the eraser.").into()
                };
            }
            Ok(_) => {
                ed.restore_selection(&uids);
                let (changed, gone) = result;
                self.status = match (tool, gone) {
                    (Tool::Smooth, _) => trn!("Smoothed {n} path.", "Smoothed {n} paths.", n = changed),
                    (_, 0) => trn!("Erased part of {n} path.", "Erased part of {n} paths.", n = changed),
                    _ => trn!("Erased {n} path entirely.", "Erased {n} paths entirely.", n = gone),
                };
            }
            Err(e) => {
                self.status = tr!("Couldn't change the path: {error}", error = e);
            }
        }
    }

    /// Open ends Join could take: of the selected paths, or (none selected) any.
    pub fn joinable_ends(&mut self, ed: &mut Editor) -> Vec<(usize, End, P)> {
        let mut idx: Vec<usize> = ed.sel_indices().into_iter().filter(|&i| ed.free(i)).collect();
        if idx.is_empty() {
            idx = (0..ed.doc.shapes.len())
                .filter(|&i| ed.in_scope(i) && ed.free(i))
                .collect();
        }
        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_uids = std::collections::HashSet::new();
        let mut out = Vec::new();
        for i in idx {
            let s = &ed.doc.shapes[i];
            let (uid, id) = (s.uid, s.id.clone());
            let fresh = if id.is_empty() {
                seen_uids.insert(uid)
            } else {
                seen_ids.insert(id)
            };
            if !fresh {
                continue;
            }
            if let Some(path) = self.outline_of(ed, i) {
                out.extend(
                    pathtools::open_ends(&path)
                        .into_iter()
                        .map(|(e, at)| (uid, e, at)),
                );
            }
        }
        out
    }

    /// The two ends the scrub joins: the one nearest where it began and the
    /// one nearest where it is now, each within `reach` of the scrub.
    pub fn join_pick(&self, reach: f64) -> Vec<(usize, End, P)> {
        let t = &self.gesture.trail;
        let (Some(&first), Some(&last)) = (t.first(), t.last()) else {
            return Vec::new();
        };
        let near: Vec<&(usize, End, P)> = self
            .gesture
            .ends
            .iter()
            .filter(|e| trail_dist(t, e.2) <= reach)
            .collect();
        let best = |to: P, not: Option<&(usize, End, P)>| {
            near.iter()
                .filter(|e| not.is_none_or(|n| (n.0, n.1) != (e.0, e.1)))
                .min_by(|a, b| a.2.dist(to).total_cmp(&b.2.dist(to)))
                .copied()
        };
        let Some(a) = best(first, None) else {
            return Vec::new();
        };
        match best(last, Some(a)) {
            Some(b) => vec![*a, *b],
            None => vec![*a],
        }
    }

    pub fn finish_scrub_join(&mut self, ed: &mut Editor, g: &Gesture, px: f64) {
        self.gesture.ends = g.ends.clone();
        self.gesture.trail = g.trail.clone();
        let pick = self.join_pick(JOIN_REACH / px);
        self.gesture = Gesture::default();
        let [(ua, ea, _), (ub, eb, _)] = pick[..] else {
            self.status = tr("Scrub from one open end to another to join them.").into();
            return;
        };
        let find = |ed: &Editor, uid| ed.doc.shapes.iter().position(|x| x.uid == uid);
        let (Some(a), Some(b)) = (find(ed, ua), find(ed, ub)) else {
            return;
        };
        let mut joined = 0;
        match self.edit(ed, |d| {
            joined = d.join_ends(a, ea, b, eb, JOIN_MERGE / px)?;
            Ok(())
        }) {
            Ok(()) => {
                ed.set_selection(&[joined]);
                self.status = if ua == ub && ea.0 == eb.0 {
                    tr("Closed the path.").into()
                } else {
                    tr("Joined.").into()
                };
            }
            Err(e) => {
                self.status = tr!("Couldn't join: {error}", error = format!("{e:#}"));
            }
        }
    }
}

/// What Clean Up took out, in the status bar (in the interface's language:
/// [`cleanup_summary`] is what agents are told).
pub fn cleanup_status(r: &CleanUpReport) -> String {
    let mut parts = Vec::new();
    if r.stray > 0 {
        parts.push(trn!("{n} stray point", "{n} stray points", n = r.stray));
    }
    if r.specks > 0 {
        parts.push(trn!("{n} tiny object", "{n} tiny objects", n = r.specks));
    }
    if r.points > 0 {
        parts.push(trn!("{n} extra point", "{n} extra points", n = r.points));
    }
    if parts.is_empty() {
        tr("Nothing to clean up.").into()
    } else {
        tr!("Removed {list}.", list = parts.join(", "))
    }
}

/// "Removed 2 stray point(s), 14 extra point(s)." (In English: agents
/// are told it.)
pub fn cleanup_summary(r: &CleanUpReport) -> String {
    let mut parts = Vec::new();
    if r.stray > 0 {
        parts.push(format!("{} stray point(s)", r.stray));
    }
    if r.specks > 0 {
        parts.push(format!("{} tiny object(s)", r.specks));
    }
    if r.points > 0 {
        parts.push(format!("{} extra point(s)", r.points));
    }
    if parts.is_empty() {
        "Nothing to clean up.".into()
    } else {
        format!("Removed {}.", parts.join(", "))
    }
}

/// A path's outline on screen.
pub fn draw_path(overlay: &mut Overlay, path: &BezPath, to: impl Fn(P) -> Pos2, c: Color32) {
    for sp in path {
        let mut pts = Vec::new();
        for (a, b) in sp.segments() {
            let s = bezier::sample(&sp.cubic(a, b), 12);
            let skip = usize::from(!pts.is_empty());
            pts.extend(s.into_iter().skip(skip).map(&to));
        }
        if pts.len() > 1 {
            overlay.add(Shape::line(pts, Stroke::new(1.0, c)));
        }
    }
}
