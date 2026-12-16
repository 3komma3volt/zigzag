//! What the stitch edit tool keeps between frames (moved from the studio's
//! `stitch_edit.rs`).

use crate::bezier::{Anchor, BezPath, SubPath};
use crate::tr;
use crate::edited::Layer;
use crate::editor::tool::Tool;
use crate::geom::P;
use epaint::emath::{Pos2, Rect, Vec2};
use std::sync::Arc;
use crate::editor::Editor;
use crate::editor::overlay::Overlay;
use crate::editor::workspace::Workspace;
use crate::i18n::tr;
use epaint::{Color32, Shape, Stroke, StrokeKind};
use crate::document::NoStitchEdit;
use crate::edited::{Stitches};
use crate::params::Kind;

/// The object whose stitches are being edited.
pub struct StitchEdit {
    /// Which (its uid).
    pub uid: usize,
    /// The tool that was in hand, to go back to.
    pub back_to: Tool,
    /// Whether its underlay and the thread carried under it are edited
    /// with its top stitching.
    pub all: bool,
    /// Its stitches as a path, as last put together, and what from.
    pub path: Option<(PathKey, Arc<Shown>)>,
}

/// What a stitch path was made from: the plan counter (`ed.replans`) for
/// stitches read from the plan, or the fingerprint of the edited ones,
/// where the object's origin is, and whether all of them were asked for.
pub type PathKey = (bool, u64, [u64; 2], bool);

/// An object's stitches as the point tools are handed them: all of them,
/// or the stretches of them that are its top stitching.
pub struct Shown {
    /// Every needle point, run by run, and what each is of.
    pub runs: Vec<Vec<P>>,
    pub layers: Vec<Vec<Layer>>,
    /// The runs the machine stops before (an appliqué's steps).
    pub stops: Vec<bool>,
    /// The stretches that are the path's subpaths, in their order: (run,
    /// from, to).
    pub sections: Vec<(usize, usize, usize)>,
    pub path: Arc<BezPath>,
    /// Whether there's underlay or carried thread among them at all.
    pub under: bool,
}

impl Shown {
    pub fn new(runs: Vec<Vec<P>>, mut layers: Vec<Vec<Layer>>, mut stops: Vec<bool>, all: bool) -> Self {
        stops.resize(runs.len(), false);
        layers.resize(runs.len(), Vec::new());
        for (of, run) in layers.iter_mut().zip(&runs) {
            of.resize(run.len(), Layer::Top);
        }
        let under = layers.iter().flatten().any(|&l| l != Layer::Top);
        let mut sections = Vec::new();
        if under && !all {
            for (r, of) in layers.iter().enumerate() {
                let mut k = 0;
                while k < of.len() {
                    let from = k;
                    while k < of.len() && of[k] == Layer::Top {
                        k += 1;
                    }
                    // (A lone top stitch point among the rest is no line
                    // to edit: it stays with them.)
                    if k - from >= 2 {
                        sections.push((r, from, k));
                    }
                    k += (k == from) as usize;
                }
            }
        }
        // (All of them asked for, or nothing on top to show instead.)
        if sections.is_empty() {
            sections = runs.iter().enumerate().map(|(r, run)| (r, 0, run.len())).collect();
        }
        let path: BezPath = sections
            .iter()
            .map(|&(r, from, to)| SubPath {
                anchors: runs[r][from..to].iter().copied().map(Anchor::corner).collect(),
                closed: false,
            })
            .collect();
        Shown { runs, layers, stops, sections, path: Arc::new(path), under }
    }

    /// What point `k` of subpath `s` is of, for a path that's this one
    /// with points moved.
    pub fn layer(&self, s: usize, k: usize) -> Layer {
        self.sections
            .get(s)
            .and_then(|&(r, from, to)| (from + k < to).then(|| self.layers[r][from + k]))
            .unwrap_or_default()
    }

    /// Whether `path` is this one with no more than points moved.
    pub fn same_points(&self, path: &BezPath) -> bool {
        path.len() == self.sections.len()
            && path.iter().zip(&self.sections).all(|(sp, &(_, from, to))| sp.anchors.len() == to - from)
    }

    /// All the stitches, with what a point tool made of the path put in
    /// place of what was handed out: points moved, added and taken out,
    /// whole subpaths taken out. What wasn't handed out stays where it
    /// was among them. `None` when `path` isn't this one edited.
    pub fn with(&self, path: &BezPath) -> Option<(Vec<Vec<P>>, Vec<Vec<Layer>>)> {
        // (Needle points have no curves between them: whatever a tool
        // made of a point's handles, it's where the point is that counts.)
        let new: Vec<Vec<P>> = path
            .iter()
            .map(|sp| sp.anchors.iter().map(|a| a.p).collect())
            .collect();
        let old = |t: usize| {
            let (r, from, to) = self.sections[t];
            &self.runs[r][from..to]
        };
        // Which stretch each subpath is. The tools add and take out points
        // and drop a subpath left with one, no more: as many as there
        // were are the same ones, and fewer are what's left of some, each
        // with points taken out only.
        let mut of: Vec<usize> = Vec::with_capacity(new.len());
        if new.len() == self.sections.len() {
            of.extend(0..new.len());
        } else {
            let mut t = 0;
            for sub in &new {
                while t < self.sections.len() && !within(sub, old(t)) {
                    t += 1;
                }
                if t == self.sections.len() {
                    return None;
                }
                of.push(t);
                t += 1;
            }
        }
        let mut runs: Vec<Vec<P>> = vec![Vec::new(); self.runs.len()];
        let mut layers: Vec<Vec<Layer>> = vec![Vec::new(); self.runs.len()];
        let mut done = vec![0usize; self.runs.len()];
        let mut next = 0;
        for (t, &(r, from, to)) in self.sections.iter().enumerate() {
            runs[r].extend_from_slice(&self.runs[r][done[r]..from]);
            layers[r].extend_from_slice(&self.layers[r][done[r]..from]);
            done[r] = to;
            if of.get(next) == Some(&t) {
                let sub = &new[next];
                next += 1;
                layers[r].extend(like(old(t), sub).into_iter().map(|k| self.layers[r][from + k]));
                runs[r].extend_from_slice(sub);
            }
        }
        for r in 0..self.runs.len() {
            runs[r].extend_from_slice(&self.runs[r][done[r]..]);
            layers[r].extend_from_slice(&self.layers[r][done[r]..]);
        }
        Some((runs, layers))
    }
}

/// Whether `sub` is `all` with points taken out.
pub fn within(sub: &[P], all: &[P]) -> bool {
    let mut rest = all.iter();
    sub.iter().all(|q| rest.any(|o| o == q))
}

/// For each point of `new` (a line of `old`'s points, some moved, added
/// or taken out), the point of `old` it is, or for one added, the one
/// before it.
pub fn like(old: &[P], new: &[P]) -> Vec<usize> {
    let last = old.len().saturating_sub(1);
    let mut o = 0;
    let mut out = Vec::with_capacity(new.len());
    for (k, q) in new.iter().enumerate() {
        let (left_new, left_old) = (new.len() - k, old.len().saturating_sub(o));
        if old.get(o) == Some(q) || left_new == left_old {
            // Itself, where it was or moved.
            out.push(o.min(last));
            o += 1;
        } else if left_new > left_old {
            // Added.
            out.push(o.saturating_sub(1).min(last));
        } else {
            // Points before it were taken out.
            while old.len() - o > left_new && old.get(o) != Some(q) {
                o += 1;
            }
            out.push(o.min(last));
            o += 1;
        }
    }
    out
}


pub const BLUE: Color32 = Color32::from_rgb(40, 140, 255);

/// More needle points in view than are drawn one by one: zoomed that far
/// out they'd be a blot, and the thread is drawn alone.
pub const MAX_DOTS: usize = 4000;

/// Whether `tool` edits needle points while an object's stitches are
/// being edited (another tool in hand leaves the mode).
pub fn point_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Direct | Tool::AddAnchor | Tool::DeleteAnchor | Tool::Lasso)
}

impl Workspace {
    /// The object whose stitches are being edited (its index), while it's
    /// still the one object selected.
    pub fn stitch_edit_index(&self, ed: &Editor) -> Option<usize> {
        let e = self.view_tools.stitch_edit.as_ref()?;
        if !ed.multi.is_empty() || !ed.images.is_empty() {
            return None;
        }
        let i = ed.sel_index()?;
        (ed.doc.shapes[i].uid == e.uid).then_some(i)
    }

    /// Whether the one object selected can have its stitches edited.
    pub fn can_edit_stitches(&self, ed: &Editor) -> bool {
        ed.multi.is_empty()
            && ed.images.is_empty()
            && ed.sel_index().is_some_and(|i| ed.doc.stitches_editable(i).is_ok())
    }

    /// Whether any selected object has stitches edited by hand.
    pub fn has_stitch_edits(&self, ed: &Editor) -> bool {
        ed.sel_indices().iter().any(|&i| ed.doc.edited_by_hand(i))
    }

    /// Go into the selected object's stitches: its needle points are the
    /// point tools' to edit, and the rest of the design is dimmed.
    pub fn enter_stitch_edit(&mut self, ed: &mut Editor) {
        let Some(i) = (ed.multi.is_empty() && ed.images.is_empty())
            .then(|| ed.sel_index())
            .flatten()
        else {
            self.status = tr("Select one object to edit its stitches.").to_string();
            return;
        };
        if let Err(why) = ed.doc.stitches_editable(i) {
            self.status = match why {
                NoStitchEdit::Trace => tr("Convert to Stitches"),
                NoStitchEdit::Text => tr("Text is edited as text. Type › Create Outlines makes shapes of it, whose stitches can be edited."),
                NoStitchEdit::NotSewn => tr("This object isn't sewn: it has no stitches to edit."),
                NoStitchEdit::ManyThreads => tr("This object is sewn in several threads or steps: its stitches can't be edited one by one."),
                NoStitchEdit::Unnamed => tr("This object's stitches can't be edited one by one."),
            }
            .to_string();
            return;
        }
        let uid = ed.doc.shapes[i].uid;
        if self.view_tools.stitch_edit.as_ref().is_some_and(|e| e.uid == uid) {
            return;
        }
        let back_to = match &self.view_tools.stitch_edit {
            Some(e) => e.back_to,
            None => self.tool,
        };
        if !point_tool(self.tool) {
            self.request_tool(Tool::Direct);
        }
        // (The tool's change may have let the selection's points go; the
        // object stays selected.)
        self.path_edit.selected.clear();
        self.view_tools.stitch_edit = Some(StitchEdit { uid, back_to, all: false, path: None });
        let name = ed.names.get(i).cloned().unwrap_or_default();
        // (An appliqué's stitching on top is its cover: the two steps
        // sewn before it are with its underlay.)
        let applique = ed.doc.shapes[i].params.kind == Some(Kind::Applique)
            && ed.doc.shapes[i].params.step.is_none()
            && ed.doc.shapes[i].stitches.as_ref().is_none_or(|e| e.stops().contains(&true));
        self.status = if applique {
            tr!(
                "Editing the stitches of \"{name}\": its satin cover. Tick Underlay for its placement line and tack-down. Esc when done.",
                name = name
            )
        } else {
            tr!(
                "Editing the stitches of \"{name}\". Drag a needle point to move it; + adds one, - takes one out. Esc when done.",
                name = name
            )
        };
    }

    /// In the stitches being edited, pick the needle points at `points`
    /// (an issue's place, to put right by hand; after the tool the mode
    /// asks for is in hand, which lets points go). False if no stitches
    /// are being edited.
    pub fn pick_stitch_points(&mut self, ed: &mut Editor, points: &[P]) -> bool {
        if self.view_tools.stitch_edit.is_none() {
            return false;
        }
        if let Some(Some(path)) = self.stitch_edit_path(ed) {
            self.path_edit.selected.clear();
            for (s, sp) in path.iter().enumerate() {
                for (k, a) in sp.anchors.iter().enumerate() {
                    if points.iter().any(|q| q.dist(a.p) < 0.5) {
                        self.path_edit.selected.push((s, k));
                    }
                }
            }
        }
        true
    }

    /// Hand the point tools the underlay and the thread carried under the
    /// object with the stitching on top, or the stitching on top alone.
    pub fn show_stitch_underlay(&mut self, all: bool) {
        if let Some(e) = &mut self.view_tools.stitch_edit
            && e.all != all
        {
            e.all = all;
            // (The points picked were points of the other path.)
            self.path_edit.selected.clear();
        }
    }

    /// Leave the stitches being edited, back to the tool that was in
    /// hand. False if none were.
    pub fn exit_stitch_edit(&mut self) -> bool {
        let Some(e) = self.view_tools.stitch_edit.take() else {
            return false;
        };
        self.path_edit.selected.clear();
        if point_tool(self.tool) && self.tool != e.back_to {
            self.request_tool(e.back_to);
        }
        self.status.clear();
        true
    }

    /// Leave the mode when what it was on is no longer there to edit: the
    /// object gone or no longer the one selected, another tool in hand.
    pub fn tidy_stitch_edit(&mut self, ed: &mut Editor) {
        if self.view_tools.stitch_edit.is_none() {
            return;
        }
        let still = self
            .stitch_edit_index(ed)
            .is_some_and(|i| ed.doc.stitches_editable(i).is_ok());
        if !still || !point_tool(self.tool) {
            // (Whatever tool is in hand by now stays in hand.)
            self.view_tools.stitch_edit = None;
        }
    }

    /// The path the point tools edit while an object's stitches are being
    /// edited: the needle points of its top stitching (or all of them,
    /// with its underlay asked for), each line of them a line of corners.
    /// `None` when the mode is off, or the object is manual stitches (its
    /// outline is its needle points: the tools edit that, as ever).
    /// `Some(None)` while its stitches aren't known yet (being planned).
    pub fn stitch_edit_path(&mut self, ed: &mut Editor) -> Option<Option<Arc<BezPath>>> {
        let i = self.stitch_edit_index(ed)?;
        let s = &ed.doc.shapes[i];
        if s.stitches.is_none() && s.params.kind == Some(Kind::Manual) {
            return None;
        }
        let uid = s.uid;
        if self.path_edit.points_of != Some(uid) {
            self.path_edit.selected.clear();
            self.path_edit.points_of = Some(uid);
        }
        let origin = [s.origin.x.to_bits(), s.origin.y.to_bits()];
        let all = self.view_tools.stitch_edit.as_ref().is_some_and(|e| e.all);
        let key: PathKey = match &s.stitches {
            Some(e) => (true, e.key(), origin, all),
            None => (false, ed.replans, origin, all),
        };
        let cached = self.view_tools.stitch_edit.as_ref().and_then(|e| e.path.clone());
        let path = match cached {
            Some((k, shown)) if k == key => Some(shown.path.clone()),
            // (Being planned: the stitches as they were, to look at.)
            Some((k, shown)) if s.stitches.is_none() && !ed.plan_is_current() && k.3 == all => {
                Some(shown.path.clone())
            }
            _ if s.stitches.is_none() && !ed.plan_is_current() => None,
            _ => {
                let (runs, layers): (Vec<Vec<P>>, Vec<Vec<Layer>>) = match &s.stitches {
                    Some(e) => (e.placed(s.origin), e.layers().to_vec()),
                    None => ed.design.shape_stitches_marked(i).into_iter().unzip(),
                };
                let stops = match &s.stitches {
                    Some(e) => e.stops().to_vec(),
                    None => ed.design.shape_stitch_stops(i),
                };
                let shown = Arc::new(Shown::new(runs, layers, stops, all));
                let path = shown.path.clone();
                if let Some(e) = &mut self.view_tools.stitch_edit {
                    e.path = Some((key, shown));
                }
                Some(path)
            }
        };
        if let Some(p) = &path {
            self.path_edit
                .selected
                .retain(|&(s, k)| p.get(s).is_some_and(|sp| k < sp.anchors.len()));
        }
        Some(path)
    }

    /// Keep what a point tool made of the stitches being edited: they're
    /// the object's from now on, sewn as they are. Hands the path back
    /// when it isn't stitches (the mode is off, or the object is manual
    /// stitches, whose outline it is).
    pub fn keep_stitch_edit(&mut self, ed: &mut Editor, path: BezPath, what: &str) -> Option<BezPath> {
        let Some(i) = self.stitch_edit_index(ed) else {
            return Some(path);
        };
        let s = &ed.doc.shapes[i];
        if s.stitches.is_none() && s.params.kind == Some(Kind::Manual) {
            return Some(path);
        }
        // (Stitches read from a plan that's being made again aren't the
        // object's any more: nothing to keep until the new ones are in.)
        if s.stitches.is_none() && !ed.plan_is_current() {
            self.status = tr("The stitches are still being worked out. Try again in a moment.").to_string();
            return None;
        }
        // The path is the stitches that were handed out, edited: the ones
        // that weren't (underlay, thread carried under the object) go back
        // in among them as they were.
        let shown = self.view_tools.stitch_edit.as_ref().and_then(|e| e.path.as_ref()).map(|(_, p)| p.clone());
        let Some((runs, layers)) = shown.as_ref().and_then(|shown| shown.with(&path)) else {
            // (Not this path edited: lines of stitches joined or cut in
            // two, say. The plan is as current as it gets: trying again
            // would do the same.)
            self.status = tr("That edit wasn't kept: needle points can be moved, added and taken out here.").to_string();
            self.path_edit.selected.clear();
            return None;
        };
        // (No needle point moved, added or taken out: a stitch bent, or a
        // handle pulled out of a point, which stitches don't have. Nothing
        // to keep, and the object isn't one edited by hand for it.)
        if shown.as_ref().is_some_and(|shown| shown.runs == runs && shown.layers == layers) {
            return None;
        }
        // (The stops between an appliqué's steps stay between them.)
        let stops = shown.map(|shown| shown.stops.clone()).unwrap_or_default();
        let Some(stitches) = Stitches::stepped_at_origin(&runs, &layers, &stops, s.origin) else {
            self.status = tr("An object keeps at least two needle points. To leave it out, set it to Don't Stitch.").to_string();
            self.path_edit.selected.clear();
            return None;
        };
        let first = s.stitches.is_none();
        match self.edit(ed, |d| {
            d.set_stitches(i, Some(stitches));
            Ok(())
        }) {
            Ok(()) => {
                self.status = if first {
                    tr!(
                        "{what} This object is now sewn as edited: changing its shape or a stitch setting makes its stitches again.",
                        what = what
                    )
                } else {
                    what.to_string()
                };
            }
            Err(e) => self.status = tr!("Couldn't edit: {error}", error = format!("{e:#}")),
        }
        None
    }

    /// Give the selected objects' stitches back to their outlines and
    /// settings: the edits made by hand are let go of (one undo step).
    pub fn discard_stitch_edits(&mut self, ed: &mut Editor) {
        let which: Vec<usize> = ed
            .sel_indices()
            .into_iter()
            .filter(|&i| ed.doc.edited_by_hand(i))
            .collect();
        if which.is_empty() {
            return;
        }
        let n = which.len();
        match self.edit(ed, |d| {
            for &i in &which {
                d.set_stitches(i, None);
            }
            Ok(())
        }) {
            Ok(()) => {
                self.path_edit.selected.clear();
                self.status = crate::trn!(
                    "Discarded the stitch edits of {n} object: its stitches are made again.",
                    "Discarded the stitch edits of {n} objects: their stitches are made again.",
                    n = n
                );
            }
            Err(e) => self.status = tr!("Couldn't edit: {error}", error = format!("{e:#}")),
        }
    }

    /// Dim the canvas under the stitches being edited.
    pub fn draw_stitch_edit_wash(&self, ed: &Editor, overlay: &mut Overlay, rect: Rect) {
        if self.stitch_edit_index(ed).is_none() {
            return;
        }
        let desk = self.look.desk;
        overlay.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(desk.r(), desk.g(), desk.b(), 170),
        );
    }

    /// The stitches being edited: the thread from needle point to needle
    /// point in the object's own color, and the points (the picked ones
    /// filled in). Underlay and carried thread, when they're shown, are
    /// fainter, so the top stitching still reads as what it is.
    pub fn draw_stitch_edit(&self, ed: &Editor, overlay: &mut Overlay, rect: Rect, path: &BezPath) {
        let Some(i) = self.stitch_edit_index(ed) else {
            return;
        };
        let [r, g, b] = ed.doc.shapes[i].color;
        let thread = Color32::from_rgb(r, g, b);
        // (A thread near the desk's own shade still shows: an edge under it.)
        let desk = self.look.desk;
        let edge = if desk.r() as u16 + desk.g() as u16 + desk.b() as u16 > 380 {
            Color32::from_black_alpha(70)
        } else {
            Color32::from_white_alpha(70)
        };
        let faint = Color32::from_rgba_unmultiplied(r, g, b, 110);
        // What each point is of, while the path is the one handed out
        // with no more than points moved (it is, but for the moment a
        // point is added or taken out).
        let shown = self
            .view_tools
            .stitch_edit
            .as_ref()
            .and_then(|e| e.path.as_ref())
            .map(|(_, shown)| shown)
            .filter(|shown| shown.under && shown.same_points(path));
        let view = self.view;
        let seen = rect.expand(6.0);
        let mut dots: Vec<(Pos2, bool)> = Vec::new();
        let mut crowded = false;
        for (s, sp) in path.iter().enumerate() {
            // The thread, in stretches that are in view and of one kind.
            let mut line: Vec<Pos2> = Vec::new();
            let mut line_top = true;
            let mut flush = |line: &mut Vec<Pos2>, top: bool| {
                if line.len() < 2 {
                    line.clear();
                } else if top {
                    overlay.add(Shape::line(line.clone(), Stroke::new(2.5, edge)));
                    overlay.add(Shape::line(std::mem::take(line), Stroke::new(1.2, thread)));
                } else {
                    overlay.add(Shape::line(std::mem::take(line), Stroke::new(1.0, faint)));
                }
            };
            let mut before: Option<(Pos2, bool, bool)> = None;
            for (k, a) in sp.anchors.iter().enumerate() {
                let at = view.to_screen(rect, a.p);
                let inside = seen.contains(at);
                let top = shown.is_none_or(|shown| shown.layer(s, k) == Layer::Top);
                match before {
                    Some((prev, was, prev_top))
                        if inside || was || Rect::from_two_pos(prev, at).intersects(seen) =>
                    {
                        // (A stitch to or from a point that isn't the top
                        // stitching's isn't the top stitching's either.)
                        let stitch_top = top && prev_top;
                        if stitch_top != line_top {
                            flush(&mut line, line_top);
                        }
                        line_top = stitch_top;
                        if line.is_empty() {
                            line.push(prev);
                        }
                        line.push(at);
                    }
                    _ => flush(&mut line, line_top),
                }
                if inside && !crowded {
                    dots.push((at, top));
                    crowded = dots.len() > MAX_DOTS;
                }
                before = Some((at, inside, top));
            }
            flush(&mut line, line_top);
        }
        if !crowded {
            // (Bigger as they come apart: a dot at a glance, a point to
            // take hold of close up.)
            let radius = (view.scale * 0.12).clamp(1.6, 3.0);
            let grey = Color32::from_gray(140);
            for (at, top) in dots {
                if top {
                    overlay.circle_filled(at, radius + 1.0, BLUE);
                    overlay.circle_filled(at, radius, Color32::WHITE);
                } else {
                    overlay.circle_filled(at, radius + 0.2, grey);
                    overlay.circle_filled(at, radius - 0.8, Color32::WHITE);
                }
            }
        }
        for &(s, k) in &self.path_edit.selected {
            let Some(a) = path.get(s).and_then(|sp| sp.anchors.get(k)) else {
                continue;
            };
            let at = view.to_screen(rect, a.p);
            if seen.contains(at) {
                let r = Rect::from_center_size(at, Vec2::splat(7.0));
                overlay.rect_filled(r, 0.0, BLUE);
                overlay.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
            }
        }
    }

    /// Whether the needle points picked have a stitch before them and one
    /// after them, within what's shown, to put a point in on.
    pub fn stitch_points_beside(&mut self, ed: &mut Editor) -> (bool, bool) {
        // (`editable_path`: a manual object's needle points are its
        // outline, which `stitch_edit_path` leaves to the tools.)
        let Some(path) = self.editable_path(ed) else {
            return (false, false);
        };
        let picked = &self.path_edit.selected;
        let before = picked.iter().any(|&(_, k)| k > 0);
        let after = picked
            .iter()
            .any(|&(s, k)| path.get(s).is_some_and(|sp| k + 1 < sp.anchors.len()));
        (before, after)
    }

    /// Put a needle point in halfway along the stitch before (or after)
    /// each one picked, and pick the new ones instead, to be dragged where
    /// they're wanted. A point at the end of its line of stitches has none
    /// on that side: it's left as it is.
    pub fn add_stitch_beside(&mut self, ed: &mut Editor, after: bool) {
        let Some(path) = self.editable_path(ed) else {
            return;
        };
        let mut path = (*path).clone();
        // The stitches to split, each by the point it starts from.
        let mut at: Vec<(usize, usize)> = self
            .path_edit
            .selected
            .iter()
            .filter_map(|&(s, k)| {
                let n = path.get(s)?.anchors.len();
                if after {
                    (k + 1 < n).then_some((s, k))
                } else {
                    (k > 0 && k < n).then(|| (s, k - 1))
                }
            })
            .collect();
        at.sort_unstable();
        at.dedup();
        if at.is_empty() {
            self.status = if self.path_edit.selected.is_empty() {
                tr("Pick a needle point first.").to_string()
            } else if after {
                tr("That's the last needle point of its line: add one before it, then drag it.").to_string()
            } else {
                tr("That's the first needle point of its line: add one after it, then drag it.").to_string()
            };
            return;
        }
        // (From the last, so the stitches still to split keep their
        // numbers; the points already added move up one.)
        let mut added: Vec<(usize, usize)> = Vec::with_capacity(at.len());
        for &(s, a) in at.iter().rev() {
            let r = self.add_point(&mut path, s, a, 0.5);
            for x in &mut added {
                if x.0 == s && x.1 >= r.1 {
                    x.1 += 1;
                }
            }
            added.push(r);
        }
        let n = added.len();
        self.path_edit.selected = added;
        self.commit_path(ed, 
            path,
            &crate::trn!("Added {n} needle point.", "Added {n} needle points.", n = n),
        );
    }

    /// A right-click on a needle point that isn't picked picks it alone,
    /// so the menu that opens is about that one.
    pub fn stitch_right_click(&mut self, ed: &mut Editor, q: P, tol: f64) {
        let Some(path) = self.editable_path(ed) else {
            return;
        };
        if let Some(r) = crate::bezier::hit_anchor(&path, q, tol)
            && !self.path_edit.selected.contains(&r)
        {
            self.path_edit.selected = vec![r];
        }
    }
}


/// The blue an edited object's mark is drawn in.
pub const EDITED_BLUE: Color32 = BLUE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn stitch_edit_path_refreshes_after_in_place_replan() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40">
            <rect id="box" x="5" y="5" width="20" height="20" fill="#c03030"/>
        </svg>"##;
        let mut ed = Editor::new(Document::from_svg(svg, "t", None).unwrap());
        ed.planner.timed = false;
        ed.set_selection(&[0]);
        let mut ws = Workspace::default();
        ws.replan(&mut ed);
        ws.enter_stitch_edit(&mut ed);
        let before = ws.stitch_edit_path(&mut ed).flatten().expect("initial stitch path");
        // In-place param change doesn't bump `doc.plan_rev()`, only `ed.replans`.
        let rev_before = ed.doc.plan_rev();
        ed.doc.shapes[0].params.angle = Some(90.0);
        assert_eq!(ed.doc.plan_rev(), rev_before);
        ws.replan(&mut ed);
        let after = ws.stitch_edit_path(&mut ed).flatten().expect("updated stitch path");
        assert_ne!(*before, *after, "stitch_edit_path must refresh when ed.replans advances");
    }
}
