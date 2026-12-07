//! Edit Stitches: one object's needle points, moved, added and taken out
//! one by one, with everything else on the canvas dimmed (an isolation
//! mode, as a group entered by a double-click is, for a single object).
//!
//! The points are edited with the point tools as any path's are (Direct
//! Selection, Add and Delete Anchor Point, the Lasso): while the mode is
//! on, the path those tools are handed is the object's stitches, each run
//! of them a line of corner points, and what they keep is the object's
//! stitches as edited by hand (`zigzag::edited`), not its outline. Going
//! in changes nothing: an object's stitches are its own, made from its
//! outline and settings, until one of them is first moved. From then on
//! it's sewn as edited (the Layers panel marks it), until its outline or
//! a stitch setting changes, or the edits are discarded: its stitches are
//! then made again, as Wilcom's are.
//!
//! What's handed over is the stitching on top: the rows of a fill, the
//! stitches across a satin. The underlay beneath it and the thread carried
//! under the object from one part to the next are needle points too, but
//! not what anyone goes in to move, and among the top stitches they read
//! as stitches too many. They stay as they are, out of sight, unless the
//! bar's Underlay switch asks for them (`Shown`).
//!
//! An object that's manual stitches already has its needle points for an
//! outline: they're edited as they always were, the mode only dims the
//! rest.

use crate::app::{Studio, Tool};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::rc::Rc;
use zigzag::bezier::{Anchor, BezPath, SubPath};
use zigzag::document::NoStitchEdit;
use zigzag::edited::{Layer, Stitches};
use zigzag::geom::P;
use zigzag::params::Kind;
use zigzag::{i18n::tr, tr};

const BLUE: Color32 = Color32::from_rgb(40, 140, 255);

/// More needle points in view than are drawn one by one: zoomed that far
/// out they'd be a blot, and the thread is drawn alone.
const MAX_DOTS: usize = 4000;

/// The object whose stitches are being edited.
pub struct StitchEdit {
    /// Which (its uid).
    pub uid: usize,
    /// The tool that was in hand, to go back to.
    back_to: Tool,
    /// Whether its underlay and the thread carried under it are edited
    /// with its top stitching.
    all: bool,
    /// Its stitches as a path, as last put together, and what from.
    path: Option<(PathKey, Rc<Shown>)>,
}

/// What a stitch path was made from: the document's revision for stitches
/// read from the plan, or the fingerprint of the edited ones, where the
/// object's origin is, and whether all of them were asked for.
type PathKey = (bool, u64, [u64; 2], bool);

/// An object's stitches as the point tools are handed them: all of them,
/// or the stretches of them that are its top stitching.
struct Shown {
    /// Every needle point, run by run, and what each is of.
    runs: Vec<Vec<P>>,
    layers: Vec<Vec<Layer>>,
    /// The runs the machine stops before (an appliqué's steps).
    stops: Vec<bool>,
    /// The stretches that are the path's subpaths, in their order: (run,
    /// from, to).
    sections: Vec<(usize, usize, usize)>,
    path: Rc<BezPath>,
    /// Whether there's underlay or carried thread among them at all.
    under: bool,
}

impl Shown {
    fn new(runs: Vec<Vec<P>>, mut layers: Vec<Vec<Layer>>, mut stops: Vec<bool>, all: bool) -> Self {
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
        Shown { runs, layers, stops, sections, path: Rc::new(path), under }
    }

    /// What point `k` of subpath `s` is of, for a path that's this one
    /// with points moved.
    fn layer(&self, s: usize, k: usize) -> Layer {
        self.sections
            .get(s)
            .and_then(|&(r, from, to)| (from + k < to).then(|| self.layers[r][from + k]))
            .unwrap_or_default()
    }

    /// Whether `path` is this one with no more than points moved.
    fn same_points(&self, path: &BezPath) -> bool {
        path.len() == self.sections.len()
            && path.iter().zip(&self.sections).all(|(sp, &(_, from, to))| sp.anchors.len() == to - from)
    }

    /// All the stitches, with what a point tool made of the path put in
    /// place of what was handed out: points moved, added and taken out,
    /// whole subpaths taken out. What wasn't handed out stays where it
    /// was among them. `None` when `path` isn't this one edited.
    fn with(&self, path: &BezPath) -> Option<(Vec<Vec<P>>, Vec<Vec<Layer>>)> {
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
fn within(sub: &[P], all: &[P]) -> bool {
    let mut rest = all.iter();
    sub.iter().all(|q| rest.any(|o| o == q))
}

/// For each point of `new` (a line of `old`'s points, some moved, added
/// or taken out), the point of `old` it is, or for one added, the one
/// before it.
fn like(old: &[P], new: &[P]) -> Vec<usize> {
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

/// Whether `tool` edits needle points while an object's stitches are
/// being edited (another tool in hand leaves the mode).
fn point_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Direct | Tool::AddAnchor | Tool::DeleteAnchor | Tool::Lasso)
}

impl Studio {
    /// The object whose stitches are being edited (its index), while it's
    /// still the one object selected.
    pub(crate) fn stitch_edit_index(&self) -> Option<usize> {
        let e = self.view_tools.stitch_edit.as_ref()?;
        if !self.layout.multi.is_empty() || !self.layout.images.is_empty() {
            return None;
        }
        let i = self.sel_index()?;
        (self.doc.shapes[i].uid == e.uid).then_some(i)
    }

    /// Whether the one object selected can have its stitches edited.
    pub fn can_edit_stitches(&self) -> bool {
        self.layout.multi.is_empty()
            && self.layout.images.is_empty()
            && self.sel_index().is_some_and(|i| self.doc.stitches_editable(i).is_ok())
    }

    /// Whether any selected object has stitches edited by hand.
    pub fn has_stitch_edits(&self) -> bool {
        self.sel_indices().iter().any(|&i| self.doc.shapes[i].stitches.is_some())
    }

    /// Go into the selected object's stitches: its needle points are the
    /// point tools' to edit, and the rest of the design is dimmed.
    pub fn enter_stitch_edit(&mut self) {
        let Some(i) = (self.layout.multi.is_empty() && self.layout.images.is_empty())
            .then(|| self.sel_index())
            .flatten()
        else {
            self.status = tr("Select one object to edit its stitches.").to_string();
            return;
        };
        if let Err(why) = self.doc.stitches_editable(i) {
            self.status = match why {
                NoStitchEdit::Text => tr("Text is edited as text. Type › Create Outlines makes shapes of it, whose stitches can be edited."),
                NoStitchEdit::NotSewn => tr("This object isn't sewn: it has no stitches to edit."),
                NoStitchEdit::ManyThreads => tr("This object is sewn in several threads or steps: its stitches can't be edited one by one."),
                NoStitchEdit::Unnamed => tr("This object's stitches can't be edited one by one."),
            }
            .to_string();
            return;
        }
        let uid = self.doc.shapes[i].uid;
        if self.view_tools.stitch_edit.as_ref().is_some_and(|e| e.uid == uid) {
            return;
        }
        let back_to = match &self.view_tools.stitch_edit {
            Some(e) => e.back_to,
            None => self.tool,
        };
        if !point_tool(self.tool) {
            self.set_tool(Tool::Direct);
        }
        // (The tool's change may have let the selection's points go; the
        // object stays selected.)
        self.path_edit.selected.clear();
        self.view_tools.stitch_edit = Some(StitchEdit { uid, back_to, all: false, path: None });
        let name = self.names.get(i).cloned().unwrap_or_default();
        // (An appliqué's stitching on top is its cover: the two steps
        // sewn before it are with its underlay.)
        let applique = self.doc.shapes[i].params.kind == Some(Kind::Applique)
            && self.doc.shapes[i].params.step.is_none()
            && self.doc.shapes[i].stitches.as_ref().is_none_or(|e| e.stops().contains(&true));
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

    /// Hand the point tools the underlay and the thread carried under the
    /// object with the stitching on top, or the stitching on top alone.
    pub(crate) fn show_stitch_underlay(&mut self, all: bool) {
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
            self.set_tool(e.back_to);
        }
        self.status.clear();
        true
    }

    /// Leave the mode when what it was on is no longer there to edit: the
    /// object gone or no longer the one selected, another tool in hand.
    pub(crate) fn tidy_stitch_edit(&mut self) {
        if self.view_tools.stitch_edit.is_none() {
            return;
        }
        let still = self
            .stitch_edit_index()
            .is_some_and(|i| self.doc.stitches_editable(i).is_ok());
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
    pub(crate) fn stitch_edit_path(&mut self) -> Option<Option<Rc<BezPath>>> {
        let i = self.stitch_edit_index()?;
        let s = &self.doc.shapes[i];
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
            None => (false, self.doc.plan_rev(), origin, all),
        };
        let cached = self.view_tools.stitch_edit.as_ref().and_then(|e| e.path.clone());
        let path = match cached {
            Some((k, shown)) if k == key => Some(shown.path.clone()),
            // (Being planned: the stitches as they were, to look at.)
            Some((k, shown)) if s.stitches.is_none() && !self.plan_is_current() && k.3 == all => {
                Some(shown.path.clone())
            }
            _ if s.stitches.is_none() && !self.plan_is_current() => None,
            _ => {
                let (runs, layers): (Vec<Vec<P>>, Vec<Vec<Layer>>) = match &s.stitches {
                    Some(e) => (e.placed(s.origin), e.layers().to_vec()),
                    None => self.design.shape_stitches_marked(i).into_iter().unzip(),
                };
                let stops = match &s.stitches {
                    Some(e) => e.stops().to_vec(),
                    None => self.design.shape_stitch_stops(i),
                };
                let shown = Rc::new(Shown::new(runs, layers, stops, all));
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
    pub(crate) fn keep_stitch_edit(&mut self, path: BezPath, what: &str) -> Option<BezPath> {
        let Some(i) = self.stitch_edit_index() else {
            return Some(path);
        };
        let s = &self.doc.shapes[i];
        if s.stitches.is_none() && s.params.kind == Some(Kind::Manual) {
            return Some(path);
        }
        // (Stitches read from a plan that's being made again aren't the
        // object's any more: nothing to keep until the new ones are in.)
        if s.stitches.is_none() && !self.plan_is_current() {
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
        match self.structural(|d| {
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
    pub fn discard_stitch_edits(&mut self) {
        let which: Vec<usize> = self
            .sel_indices()
            .into_iter()
            .filter(|&i| self.doc.shapes[i].stitches.is_some())
            .collect();
        if which.is_empty() {
            return;
        }
        let n = which.len();
        match self.structural(|d| {
            for &i in &which {
                d.set_stitches(i, None);
            }
            Ok(())
        }) {
            Ok(()) => {
                self.path_edit.selected.clear();
                self.status = zigzag::trn!(
                    "Discarded the stitch edits of {n} object: its stitches are made again.",
                    "Discarded the stitch edits of {n} objects: their stitches are made again.",
                    n = n
                );
            }
            Err(e) => self.status = tr!("Couldn't edit: {error}", error = format!("{e:#}")),
        }
    }

    /// Before a change is kept as an undo step: objects whose outline or
    /// stitch settings it changed lose their stitch edits (their stitches
    /// are made again), and the status line says so.
    pub(crate) fn settle_stitch_edits(&mut self, before: &zigzag::document::Document) {
        let lost = self.doc.drop_stale_stitches(before);
        self.say_stitch_edits_lost(lost.len());
    }

    pub(crate) fn say_stitch_edits_lost(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        self.status = zigzag::trn!(
            "The stitch edits of {n} object are gone: its stitches were made again. Undo brings them back.",
            "The stitch edits of {n} objects are gone: their stitches were made again. Undo brings them back.",
            n = n
        );
    }

    /// Dim the canvas under the stitches being edited.
    pub(crate) fn draw_stitch_edit_wash(&self, painter: &egui::Painter, rect: Rect) {
        if self.stitch_edit_index().is_none() {
            return;
        }
        let desk = crate::theme::pal(painter.ctx()).desk;
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(desk.r(), desk.g(), desk.b(), 170),
        );
    }

    /// The stitches being edited: the thread from needle point to needle
    /// point in the object's own color, and the points (the picked ones
    /// filled in). Underlay and carried thread, when they're shown, are
    /// fainter, so the top stitching still reads as what it is.
    pub(crate) fn draw_stitch_edit(&self, painter: &egui::Painter, rect: Rect, path: &BezPath) {
        let Some(i) = self.stitch_edit_index() else {
            return;
        };
        let [r, g, b] = self.doc.shapes[i].color;
        let thread = Color32::from_rgb(r, g, b);
        // (A thread near the desk's own shade still shows: an edge under it.)
        let desk = crate::theme::pal(painter.ctx()).desk;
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
            let flush = |line: &mut Vec<Pos2>, top: bool| {
                if line.len() < 2 {
                    line.clear();
                } else if top {
                    painter.add(egui::Shape::line(line.clone(), Stroke::new(2.5, edge)));
                    painter.add(egui::Shape::line(std::mem::take(line), Stroke::new(1.2, thread)));
                } else {
                    painter.add(egui::Shape::line(std::mem::take(line), Stroke::new(1.0, faint)));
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
                    painter.circle_filled(at, radius + 1.0, BLUE);
                    painter.circle_filled(at, radius, Color32::WHITE);
                } else {
                    painter.circle_filled(at, radius + 0.2, grey);
                    painter.circle_filled(at, radius - 0.8, Color32::WHITE);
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
                painter.rect_filled(r, 0.0, BLUE);
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
            }
        }
    }

    /// Whether the needle points picked have a stitch before them and one
    /// after them, within what's shown, to put a point in on.
    pub(crate) fn stitch_points_beside(&mut self) -> (bool, bool) {
        // (`editable_path`: a manual object's needle points are its
        // outline, which `stitch_edit_path` leaves to the tools.)
        let Some(path) = self.editable_path() else {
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
    pub(crate) fn add_stitch_beside(&mut self, after: bool) {
        let Some(path) = self.editable_path() else {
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
        self.commit_path(
            path,
            &zigzag::trn!("Added {n} needle point.", "Added {n} needle points.", n = n),
        );
    }

    /// A right-click on a needle point that isn't picked picks it alone,
    /// so the menu that opens is about that one.
    pub(crate) fn stitch_right_click(&mut self, q: P, tol: f64) {
        let Some(path) = self.editable_path() else {
            return;
        };
        if let Some(r) = zigzag::bezier::hit_anchor(&path, q, tol)
            && !self.path_edit.selected.contains(&r)
        {
            self.path_edit.selected = vec![r];
        }
    }

    /// The canvas's right-click menu while an object's stitches are being
    /// edited: about its needle points, not the object (whose Delete
    /// would take the whole object away).
    pub(crate) fn stitch_point_menu(&mut self, ui: &mut egui::Ui) {
        use crate::flyout::{RowIcon, menu_row, menu_separator};
        use crate::icons::Icon;
        let Some(i) = self.stitch_edit_index() else {
            return;
        };
        let n = self.path_edit.selected.len();
        let (before, after) = self.stitch_points_beside();
        if menu_row(ui, RowIcon::Icon(Icon::Plus), tr("Add Point Before"), "", false, before)
            .on_hover_text(tr("A needle point halfway along the stitch before the one picked"))
            .clicked()
        {
            self.add_stitch_beside(false);
            ui.close();
        }
        if menu_row(ui, RowIcon::Icon(Icon::Plus), tr("Add Point After"), "", false, after)
            .on_hover_text(tr("A needle point halfway along the stitch after the one picked"))
            .clicked()
        {
            self.add_stitch_beside(true);
            ui.close();
        }
        let del = ui
            .ctx()
            .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::Backspace));
        let esc = ui
            .ctx()
            .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::Escape));
        let label = if n > 1 { tr("Delete Points") } else { tr("Delete Point") };
        if menu_row(ui, RowIcon::Icon(Icon::Minus), label, &del, false, n > 0).clicked() {
            self.delete_selected_points();
            ui.close();
        }
        menu_separator(ui);
        let (under, all) = match &self.view_tools.stitch_edit {
            Some(e) => (e.path.as_ref().is_some_and(|(_, shown)| shown.under), e.all),
            None => (false, false),
        };
        if under && menu_row(ui, RowIcon::None, tr("Underlay"), "", all, true).clicked() {
            self.show_stitch_underlay(!all);
            ui.close();
        }
        if self.doc.shapes[i].stitches.is_some()
            && menu_row(ui, RowIcon::None, tr("Discard Edits"), "", false, true).clicked()
        {
            self.discard_stitch_edits();
            ui.close();
        }
        if menu_row(ui, RowIcon::None, tr("Done"), &esc, false, true).clicked() {
            self.exit_stitch_edit();
            ui.close();
        }
    }

    /// The bar shown while an object's stitches are being edited: Done,
    /// and where it is (Document › a group it's in › its name › Stitches).
    /// False when the mode is off.
    pub(crate) fn stitch_edit_bar(&mut self, ctx: &egui::Context, id: egui::Id, rect: Rect) -> bool {
        let Some(i) = self.stitch_edit_index() else {
            return false;
        };
        let name = self.names.get(i).cloned().unwrap_or_default();
        let edited = self.doc.shapes[i].stitches.is_some();
        // (Something beneath the top stitching to ask for, and whether
        // it's asked for.)
        let (under, mut all) = match &self.view_tools.stitch_edit {
            Some(e) => (e.path.as_ref().is_some_and(|(_, shown)| shown.under), e.all),
            None => (false, false),
        };
        let was_all = all;
        let mut done = false;
        let mut discard = false;
        // (Out to the document, or to one of the groups entered.)
        let mut go_to: Option<usize> = None;
        egui::Area::new(id.with("stitches"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.left_top() + Vec2::new(12.0, 10.0))
            .constrain_to(rect)
            .show(ctx, |ui| {
                ui.set_max_width(crate::theme::canvas_bar_width(rect));
                let p = crate::theme::pal_ui(ui);
                egui::Frame::new()
                    .fill(p.toolbar)
                    .stroke(Stroke::new(1.0, p.separator))
                    .corner_radius(7.0)
                    .inner_margin(egui::Margin::symmetric(
                        crate::theme::space::S as i8,
                        crate::theme::space::XS as i8,
                    ))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = crate::theme::space::XS;
                            if ui
                                .add(egui::Button::new(tr("Done")).small())
                                .on_hover_text(tr("Leave this object's stitches (Esc)"))
                                .clicked()
                            {
                                done = true;
                            }
                            ui.add_space(crate::theme::space::XS);
                            let crumbs: Vec<String> = std::iter::once(tr("Document").to_string())
                                .chain(self.layout.isolated.iter().map(|g| self.group_label(g)))
                                .collect();
                            let chevron = |ui: &mut egui::Ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                crate::icons::paint(
                                    ui.painter(),
                                    r,
                                    crate::icons::Icon::ChevronRight,
                                    p.tertiary,
                                );
                            };
                            for (k, crumb) in crumbs.iter().enumerate() {
                                if k > 0 {
                                    chevron(ui);
                                }
                                let text = egui::RichText::new(crumb).size(12.0).color(p.secondary);
                                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                    go_to = Some(k);
                                }
                            }
                            chevron(ui);
                            ui.label(egui::RichText::new(&name).size(12.0).color(p.secondary));
                            chevron(ui);
                            ui.label(egui::RichText::new(tr("Stitches")).size(12.0).color(p.text).strong());
                            ui.add_space(crate::theme::space::S);
                            ui.label(
                                egui::RichText::new(tr("+ add · − remove · right-click for more"))
                                    .size(12.0)
                                    .color(p.tertiary),
                            )
                            .on_hover_text(tr(
                                "+ (Add Anchor Point): click on a stitch to put a needle point in. − or Delete: take the picked ones out. Right-click a point to add one before or after it.",
                            ));
                            if under {
                                ui.add_space(crate::theme::space::S);
                                ui.checkbox(&mut all, egui::RichText::new(tr("Underlay")).size(12.0))
                                    .on_hover_text(tr(
                                        "Edit the underlay and the thread carried under the object as well as the stitching on top",
                                    ));
                            }
                            if edited {
                                ui.add_space(crate::theme::space::S);
                                if ui
                                    .add(egui::Button::new(tr("Discard Edits")).small())
                                    .on_hover_text(tr("Make this object's stitches from its shape and settings again"))
                                    .clicked()
                                {
                                    discard = true;
                                }
                            }
                        });
                    });
            });
        if all != was_all {
            self.show_stitch_underlay(all);
        }
        if discard {
            self.discard_stitch_edits();
        }
        if done || go_to.is_some() {
            self.exit_stitch_edit();
        }
        if let Some(k) = go_to {
            while self.layout.isolated.len() > k {
                self.exit_group();
            }
        }
        true
    }
}

/// The mark of an object whose stitches were edited by hand: a stitch
/// line with two of its needle points picked out, where its stitch type's
/// picture is otherwise.
pub fn draw_edited_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    let pts = [at(0.0, 0.8), at(0.3, 0.25), at(0.68, 0.75), at(1.0, 0.2)];
    p.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.2, c)));
    for q in [pts[1], pts[2]] {
        p.rect_filled(Rect::from_center_size(q, Vec2::splat(4.4)), 0.0, c);
    }
}

/// The blue an edited object's mark is drawn in.
pub const EDITED_BLUE: Color32 = BLUE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Action;
    use eframe::egui::Key;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    /// Two squares 6 mm apart, sewn in one piece of thread, the right one
    /// selected and its plan made.
    fn studio() -> (Harness<'static, Studio>, usize) {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.run_steps(2);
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
        planned(&mut h);
        (h, right)
    }

    fn planned(h: &mut Harness<'_, Studio>) {
        for _ in 0..300 {
            h.run_steps(1);
            if h.state().plan_is_current() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.run_steps(3);
        assert!(h.state().plan_is_current());
    }

    fn on_screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        h.state().view.to_screen(h.state().canvas_rect, p)
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(2);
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

    fn points(h: &mut Harness<'_, Studio>) -> Vec<Vec<P>> {
        h.state_mut()
            .editable_path()
            .map_or(Vec::new(), |p| p.iter().map(|sp| sp.anchors.iter().map(|a| a.p).collect()).collect())
    }

    fn sewn(h: &Harness<'_, Studio>, i: usize) -> Vec<Vec<P>> {
        h.state().design.shape_stitches(i)
    }

    /// The object's stitching on top as planned, stretch by stretch, and
    /// how many of its needle points are of something else.
    fn on_top(h: &Harness<'_, Studio>, i: usize) -> (Vec<Vec<P>>, usize) {
        let (mut out, mut rest) = (Vec::new(), 0);
        for (run, of) in h.state().design.shape_stitches_marked(i) {
            let mut line = Vec::new();
            for (q, l) in run.into_iter().zip(of) {
                if l == Layer::Top {
                    line.push(q);
                } else {
                    rest += 1;
                    if !line.is_empty() {
                        out.push(std::mem::take(&mut line));
                    }
                }
            }
            if !line.is_empty() {
                out.push(line);
            }
        }
        (out, rest)
    }

    /// The needle points of the object's kept stitches that are `layer`'s.
    fn kept(h: &Harness<'_, Studio>, i: usize, layer: Layer) -> Vec<P> {
        let s = &h.state().doc.shapes[i];
        let e = s.stitches.as_ref().expect("stitches edited by hand");
        e.placed(s.origin)
            .into_iter()
            .flatten()
            .zip(e.layers().iter().flatten())
            .filter(|(_, l)| **l == layer)
            .map(|(q, _)| q)
            .collect()
    }

    /// A needle point of the object with room round it: not within 3 mm
    /// of another (so a press on it, and on where it's dragged to, is on
    /// nothing else).
    fn lone_point(h: &mut Harness<'_, Studio>) -> (usize, usize, P) {
        let runs = points(h);
        let all: Vec<P> = runs.iter().flatten().copied().collect();
        for (s, run) in runs.iter().enumerate() {
            for (k, &q) in run.iter().enumerate() {
                if all.iter().filter(|o| o.dist(q) < 2.0).count() == 1 {
                    return (s, k, q);
                }
            }
        }
        panic!("no needle point on its own");
    }

    #[test]
    fn going_into_an_objects_stitches_changes_nothing_until_a_point_is_moved() {
        let (mut h, i) = studio();
        let own = sewn(&h, i);
        assert!(own.iter().map(Vec::len).sum::<usize>() > 50);
        let (undo, tool) = (h.state().undo.len(), h.state().tool);
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        // Its needle points are the path the point tools edit.
        assert_eq!(h.state().tool, Tool::Direct);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        let (top, under) = on_top(&h, i);
        assert!(under > 10, "a fill has underlay: {under}");
        assert_eq!(points(&mut h), top, "its stitching on top");
        assert!(h.state().doc.shapes[i].stitches.is_none(), "looking changes nothing");
        assert_eq!(h.state().undo.len(), undo);
        let left = sewn(&h, 1 - i);

        // One dragged: the object is sewn as edited, the rest as it was.
        let (s, k, q) = lone_point(&mut h);
        let to = q + P::new(3.0, -4.0);
        let (from, onto) = (on_screen(&h, q), on_screen(&h, to));
        drag(&mut h, from, onto);
        assert_eq!(h.state().undo.len(), undo + 1, "one undo step");
        assert!(h.state().doc.shapes[i].stitches.is_some());
        assert_eq!(h.state().stitch_edit_index(), Some(i), "still in its stitches");
        planned(&mut h);
        let now = sewn(&h, i);
        assert_eq!(now.len(), own.len());
        let shown = points(&mut h);
        assert!(shown[s][k].dist(to) < 0.3, "{:?} for {to:?}", shown[s][k]);
        assert_eq!(now.iter().map(Vec::len).sum::<usize>(), own.iter().map(Vec::len).sum::<usize>());
        for (a, b) in now.iter().flatten().zip(own.iter().flatten()) {
            assert!(a.dist(*b) < 0.11 || b.dist(q) < 1e-9, "{a:?} was {b:?}");
        }
        assert_eq!(sewn(&h, 1 - i), left, "the other object's stitches are its own");
        assert_eq!(shown.iter().map(Vec::len).sum::<usize>(), top.iter().map(Vec::len).sum::<usize>());

        // Undone: its stitches are made from its shape again.
        h.state_mut().apply_history(crate::app::History::Undo);
        planned(&mut h);
        assert!(h.state().doc.shapes[i].stitches.is_none());
        assert_eq!(sewn(&h, i), own);

        // Esc lets go of the picked point, then leaves, back to the tool
        // that was in hand.
        assert!(!h.state().path_edit.selected.is_empty());
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().path_edit.selected.is_empty());
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().tool, tool);
        assert_eq!(h.state().sel_index(), Some(i), "the object is still selected");
    }

    /// Needle points have no curves between them: a stitch bent, or a
    /// handle pulled out of a point, moves none, and the object isn't one
    /// edited by hand for it.
    #[test]
    fn a_stitch_bent_or_a_handle_pulled_out_is_no_edit() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let undo = h.state().undo.len();
        let own = sewn(&h, i);
        let (s, k, q) = lone_point(&mut h);

        // As a point tool leaves the path: the points where they were, a
        // handle out of one of them.
        let mut bent = (*h.state_mut().editable_path().unwrap()).clone();
        bent[s].anchors[k].h_out = q + P::new(12.0, 7.0);
        h.state_mut().commit_path(bent, "Moved a handle.");
        h.run_steps(3);
        assert!(h.state().doc.shapes[i].stitches.is_none(), "not edited by hand");
        assert_eq!(h.state().undo.len(), undo, "nor an undo step");
        assert!(
            h.state_mut().editable_path().unwrap().iter().flat_map(|sp| &sp.anchors).all(|a| !a.has_handles()),
            "its needle points are corners still"
        );

        // By hand: a stitch Option-dragged with Direct Selection, which
        // bends a line between two points of a path.
        let path = h.state_mut().editable_path().unwrap();
        let (a, b) = (path[s].anchors[k].p, path[s].anchors[if k > 0 { k - 1 } else { k + 1 }].p);
        let from = on_screen(&h, a.lerp(b, 0.5));
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        drag(&mut h, from, from + Vec2::new(14.0, -18.0));
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(2);
        assert_eq!(h.state().stitch_edit_index(), Some(i), "still in its stitches");
        assert!(h.state().doc.shapes[i].stitches.is_none(), "not edited by hand");
        assert_eq!(h.state().undo.len(), undo);
        planned(&mut h);
        assert_eq!(sewn(&h, i), own);

        // A point moved is an edit, as ever.
        let (_, _, q) = lone_point(&mut h);
        let from = on_screen(&h, q);
        let to = on_screen(&h, q + P::new(3.0, -4.0));
        drag(&mut h, from, to);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert!(h.state().doc.shapes[i].stitches.is_some());
        assert_eq!(h.state().undo.len(), undo + 1);
    }

    /// As it was reported: a rectangle made an appliqué, then a
    /// double-click on it, or Object › Edit Stitches.
    #[test]
    fn an_appliques_stitches_are_edited_and_its_stops_stay() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::Kind(Kind::Applique));
        planned(&mut h);
        assert_eq!(h.state().doc.shapes[i].params.kind, Some(Kind::Applique));
        // (The square beside it and its placement line, a stop, its
        // tack-down, a stop, its cover.)
        assert_eq!(h.state().design.blocks.len(), 3);
        assert_eq!(h.state().design.shape_stitch_stops(i), [false, true, true]);
        assert!(h.state().can_edit_stitches(), "Object › Edit Stitches is there for it");
        let own = sewn(&h, i);
        let undo = h.state().undo.len();

        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[]);
        h.run_steps(3);
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let at = on_screen(&h, b.min.lerp(b.max, 0.3));
        h.hover_at(at);
        h.run_steps(30);
        for _ in 0..2 {
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
            h.run_steps(1);
        }
        h.run_steps(2);
        assert_eq!(h.state().stitch_edit_index(), Some(i), "{}", h.state().status);
        assert!(h.state().status.contains("satin cover"), "{}", h.state().status);
        // What's handed over is its cover; the steps under it wait for
        // the Underlay switch.
        let (top, under) = on_top(&h, i);
        assert_eq!(points(&mut h), top);
        assert!(top.iter().flatten().all(|q| own[2].contains(q)), "all of the cover's");
        assert!(under >= own[0].len() + own[1].len());
        assert!(h.state().doc.shapes[i].stitches.is_none(), "looking changes nothing");

        // A point of the cover moved: sewn as edited, in its three steps.
        let (_, _, q) = lone_point(&mut h);
        let to = q + P::new(3.0, -4.0);
        let (from, onto) = (on_screen(&h, q), on_screen(&h, to));
        drag(&mut h, from, onto);
        assert_eq!(h.state().undo.len(), undo + 1, "{}", h.state().status);
        let kept = h.state().doc.shapes[i].stitches.clone().expect("kept as edited");
        assert_eq!(kept.stops(), [false, true, true]);
        planned(&mut h);
        assert_eq!(h.state().design.blocks.len(), 3, "the machine still stops twice");
        let now = sewn(&h, i);
        assert_eq!(now.len(), 3);
        assert_eq!((now[0].len(), now[1].len(), now[2].len()), (own[0].len(), own[1].len(), own[2].len()));
        assert!(now[2].iter().any(|p| p.dist(to) < 0.1) && !now[2].iter().any(|p| p.dist(q) < 0.1));
        // Saved and opened again, the stops are still between them.
        let svg = h.state().doc.to_svg().unwrap();
        let again = zigzag::document::Document::from_svg(&svg, "t", None).unwrap();
        let j = again.shapes.iter().position(|s| s.stitches.is_some()).expect("its stitches");
        assert_eq!(again.shapes[j].stitches.as_ref().unwrap().stops(), [false, true, true]);
        assert_eq!(again.plan().blocks.len(), 3);

        // With Underlay ticked, the placement line and tack-down too; a
        // point of the placement line moved leaves the stops where they were.
        h.state_mut().show_stitch_underlay(true);
        h.run_steps(3);
        let all = points(&mut h);
        assert_eq!(all.len(), 3, "its three steps");
        let q = all[0][2];
        let to = q + P::new(0.0, -6.0);
        let (from, onto) = (on_screen(&h, q), on_screen(&h, to));
        drag(&mut h, from, onto);
        assert_eq!(h.state().undo.len(), undo + 2, "{}", h.state().status);
        let kept = h.state().doc.shapes[i].stitches.clone().unwrap();
        assert_eq!(kept.stops(), [false, true, true]);
        planned(&mut h);
        assert_eq!(h.state().design.blocks.len(), 3);
        assert!(sewn(&h, i)[0].iter().any(|p| p.dist(to) < 0.1));

        // Discarded: an appliqué as its shape and settings make it.
        h.state_mut().discard_stitch_edits();
        planned(&mut h);
        assert!(h.state().doc.shapes[i].stitches.is_none());
        assert_eq!(h.state().design.blocks.len(), 3);
        assert_eq!(sewn(&h, i), own);
    }

    #[test]
    fn a_double_click_on_an_object_goes_into_its_stitches() {
        let (mut h, i) = studio();
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[]);
        h.run_steps(3);
        // (Off its middle: a selected fill's direction line runs through
        // that, and a double-click on the line takes up the Fill Angle tool.)
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let at = on_screen(&h, b.min.lerp(b.max, 0.3));
        h.hover_at(at);
        h.run_steps(30);
        for _ in 0..2 {
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
            h.run_steps(1);
        }
        h.run_steps(2);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert_eq!(h.state().sel_index(), Some(i));
        assert_eq!(h.state().tool, Tool::Direct);
        assert!(h.state().doc.shapes[i].stitches.is_none());
        // Out again by Esc, with the Selection tool back in hand; and what
        // has no stitches of its own to edit says why instead.
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().tool, Tool::Select);
        h.state_mut().doc.shapes[i].params.kind = Some(zigzag::params::Kind::Skip);
        assert!(!h.state().can_edit_stitches(), "the command is greyed out");
        h.state_mut().enter_stitch_edit();
        h.run_steps(2);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert!(h.state().status.contains("isn't sewn"), "{}", h.state().status);
    }

    #[test]
    fn a_double_click_with_direct_selection_goes_into_an_objects_stitches_too() {
        let (mut h, i) = studio();
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[]);
        h.run_steps(3);
        let twice = |h: &mut Harness<'_, Studio>, at: Pos2| {
            h.hover_at(at);
            h.run_steps(30);
            for _ in 0..2 {
                h.drag_at(at);
                h.run_steps(1);
                h.drop_at(at);
                h.run_steps(1);
            }
            h.run_steps(2);
        };
        // On a point of its outline: the point is picked, and that's all.
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let corner = on_screen(&h, b.min);
        twice(&mut h, corner);
        assert_eq!(h.state().sel_index(), Some(i));
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().path_edit.selected.len(), 1);
        // On its fill (off the direction line through its middle).
        let at = on_screen(&h, b.min.lerp(b.max, 0.3));
        twice(&mut h, at);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert_eq!(h.state().tool, Tool::Direct);
        assert!(h.state().doc.shapes[i].stitches.is_none());
        assert!(b.center().dist(crate::app::shape_bounds(&h.state().doc.shapes[i]).center()) < 1e-6);
        // Esc leaves, the tool still in hand.
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().tool, Tool::Direct);
        // On its outline between two points, with it selected.
        let edge = on_screen(&h, P::new((b.min.x + b.max.x) / 2.0, b.min.y));
        twice(&mut h, edge);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        // In its stitches, one click clear of them picks nothing up and
        // stays in; a double-click among them stays in too.
        let other = on_screen(&h, {
            let o = crate::app::shape_bounds(&h.state().doc.shapes[1 - i]);
            o.min.lerp(o.max, 0.3)
        });
        click(&mut h, other);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert_eq!(h.state().sel_index(), Some(i));
        h.run_steps(40);
        let among = on_screen(&h, b.min.lerp(b.max, 0.31));
        twice(&mut h, among);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        // A double-click clear of them comes back out, as out of a group
        // (VectorCraft's and Illustrator's isolation mode): the object
        // still selected, the other one not gone into.
        h.run_steps(40);
        twice(&mut h, other);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().sel_index(), Some(i));
        assert_eq!(h.state().tool, Tool::Direct);
    }

    #[test]
    fn a_double_click_beside_the_object_inside_the_box_round_it_leaves_its_stitches() {
        let (mut h, _) = studio();
        // An L: the top right of the box round it is empty canvas.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40">
            <path id="ell" d="M0 0H10V20H30V30H0Z" fill="#aa0000"/></svg>"##;
        let s = h.state_mut();
        assert!(!s.run_tool("add_svg", &json!({ "svg": svg, "replace": true })).is_error);
        s.request_fit();
        let i = s.names.iter().position(|n| n == "ell").unwrap();
        s.set_selection(&[i]);
        planned(&mut h);
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        let twice = |h: &mut Harness<'_, Studio>, at: Pos2| {
            h.hover_at(at);
            h.run_steps(30);
            for _ in 0..2 {
                h.drag_at(at);
                h.run_steps(1);
                h.drop_at(at);
                h.run_steps(1);
            }
            h.run_steps(2);
        };
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let at = |x: f64, y: f64| P::new(b.min.x + (b.max.x - b.min.x) * x, b.min.y + (b.max.y - b.min.y) * y);
        // In the foot of the L, between two rows of stitches: still in.
        let inside = on_screen(&h, at(0.7, 0.84));
        twice(&mut h, inside);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        // In the empty corner of its box: out.
        h.run_steps(40);
        let beside = on_screen(&h, at(0.7, 0.3));
        twice(&mut h, beside);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().sel_index(), Some(i));
    }

    #[test]
    fn the_double_click_that_leaves_an_objects_stitches_goes_into_no_others() {
        // Gone into with the Selection tool, which is handed back on the
        // way out: the same double-click isn't then its own, to go into
        // the stitches of the object it came out over.
        let (mut h, i) = studio();
        h.state_mut().set_tool(Tool::Select);
        h.run_steps(3);
        let twice = |h: &mut Harness<'_, Studio>, at: Pos2| {
            h.hover_at(at);
            h.run_steps(30);
            for _ in 0..2 {
                h.drag_at(at);
                h.run_steps(1);
                h.drop_at(at);
                h.run_steps(1);
            }
            h.run_steps(2);
        };
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let on = on_screen(&h, b.min.lerp(b.max, 0.3));
        twice(&mut h, on);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert_eq!(h.state().tool, Tool::Direct);
        h.run_steps(40);
        let other = on_screen(&h, {
            let o = crate::app::shape_bounds(&h.state().doc.shapes[1 - i]);
            o.min.lerp(o.max, 0.3)
        });
        twice(&mut h, other);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().sel_index(), Some(i));
        assert_eq!(h.state().tool, Tool::Select);
    }

    #[test]
    fn a_click_on_another_objects_connection_leaves_the_stitches_being_edited_alone() {
        // The first sewn of the two: the thread to the other one is the
        // other one's connection.
        let (mut h, right) = studio();
        let i = 1 - right;
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[i]);
        h.run_steps(3);
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        let uid = h.state().doc.shapes[right].uid;
        let ways = h.state().connections();
        let way = &ways.iter().find(|c| c.uid == uid).expect("a connection to the second").way;
        // Where it crosses the gap between the two, in the open.
        let gap = {
            let (l, r) = (
                crate::app::shape_bounds(&h.state().doc.shapes[i]),
                crate::app::shape_bounds(&h.state().doc.shapes[right]),
            );
            (l.max.x + r.min.x) / 2.0
        };
        let q = way
            .windows(2)
            .find(|w| (w[0].x - gap) * (w[1].x - gap) <= 0.0 && w[0].x != w[1].x)
            .map(|w| w[0].lerp(w[1], (gap - w[0].x) / (w[1].x - w[0].x)))
            .expect("it crosses the gap");
        let at = on_screen(&h, q);
        h.hover_at(at);
        h.run_steps(30);
        click(&mut h, at);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        assert_eq!(h.state().sel_index(), Some(i));
    }

    /// A click with the right button.
    fn right_click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(1);
        }
        h.run_steps(3);
    }

    /// Where the needle point at `q` is among the ones handed out.
    fn found(h: &mut Harness<'_, Studio>, q: P) -> (usize, usize) {
        let runs = points(h);
        for (s, run) in runs.iter().enumerate() {
            if let Some(k) = run.iter().position(|p| p.dist(q) < 0.11) {
                return (s, k);
            }
        }
        panic!("no needle point at {q:?}");
    }

    #[test]
    fn a_right_click_on_a_needle_point_adds_one_before_or_after_it_or_takes_it_out() {
        let (mut h, i) = studio();
        let objects = h.state().doc.shapes.len();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let before: usize = points(&mut h).iter().map(Vec::len).sum();
        // A point with room round it, and stitches on both sides.
        let runs = points(&mut h);
        let all: Vec<P> = runs.iter().flatten().copied().collect();
        let (s, k) = runs
            .iter()
            .enumerate()
            .flat_map(|(s, run)| (1..run.len().saturating_sub(1)).map(move |k| (s, k)))
            .find(|&(s, k)| all.iter().filter(|o| o.dist(runs[s][k]) < 2.0).count() == 1)
            .expect("a needle point on its own, between two");
        let (prev, q, next) = (runs[s][k - 1], runs[s][k], runs[s][k + 1]);
        // The right-click picks it, and the menu is about needle points.
        { let at = on_screen(&h, q); right_click(&mut h, at); }
        assert_eq!(h.state().path_edit.selected, vec![(s, k)]);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::MenuItem, "Duplicate").is_none(), "not the object's menu");
        assert!(h.query_by_role_and_label(egui::accesskit::Role::MenuItem, "Add Point After").is_some());
        h.get_by_label("Add Point After").click();
        h.run_steps(3);
        planned(&mut h);
        assert_eq!(h.state().stitch_edit_index(), Some(i), "still in its stitches");
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), before + 1);
        let (s1, k1) = found(&mut h, q);
        assert!(points(&mut h)[s1][k1 + 1].dist(q.lerp(next, 0.5)) < 0.11, "halfway to the next");
        assert_eq!(h.state().path_edit.selected, vec![(s1, k1 + 1)], "the new one picked");
        // Before it.
        { let at = on_screen(&h, q); right_click(&mut h, at); }
        assert_eq!(h.state().path_edit.selected, vec![(s1, k1)]);
        h.get_by_label("Add Point Before").click();
        h.run_steps(3);
        planned(&mut h);
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), before + 2);
        let (s2, k2) = found(&mut h, q);
        assert!(points(&mut h)[s2][k2 - 1].dist(prev.lerp(q, 0.5)) < 0.11, "halfway from the one before");
        // Delete takes the point out, not the object.
        { let at = on_screen(&h, q); right_click(&mut h, at); }
        h.get_by_label("Delete Point").click();
        h.run_steps(3);
        planned(&mut h);
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), before + 1);
        assert_eq!(h.state().doc.shapes.len(), objects, "the object stays");
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        // Done leaves.
        { let at = on_screen(&h, prev); right_click(&mut h, at); }
        h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Done").click();
        h.run_steps(3);
        assert!(h.state().view_tools.stitch_edit.is_none());
    }

    /// An object that's manual stitches (a machine file's, opened) has
    /// its needle points as its outline: the right-click picks one there
    /// too, and Add Point Before and After work on it.
    #[test]
    fn a_manual_objects_needle_points_take_the_right_click_menu() {
        use zigzag::params::Kind;
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::Kind(Kind::Manual));
        planned(&mut h);
        assert_eq!(h.state().doc.shapes[i].params.kind, Some(Kind::Manual));
        assert!(h.state().doc.shapes[i].stitches.is_none());
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        let (s, k, q) = lone_point(&mut h);
        let last = points(&mut h)[s].len() - 1;
        h.state_mut().path_edit.selected = vec![(s, if k == 0 { last } else { 0 })];
        h.state_mut().stitch_right_click(q, 0.5);
        assert_eq!(h.state().path_edit.selected, vec![(s, k)], "the point clicked, picked alone");
        let (b, a) = h.state_mut().stitch_points_beside();
        assert_eq!((b, a), (k > 0, k < last));
        let before = points(&mut h)[s].len();
        h.state_mut().add_stitch_beside(k == 0);
        planned(&mut h);
        assert_eq!(points(&mut h)[s].len(), before + 1, "{}", h.state().status);
    }

    #[test]
    fn a_point_is_added_after_the_last_of_its_line_only_before_it() {
        let (mut h, _) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let runs = points(&mut h);
        let (s, k) = (0, runs[0].len() - 1);
        h.state_mut().path_edit.selected = vec![(s, k)];
        assert_eq!(h.state_mut().stitch_points_beside(), (true, false));
        h.state_mut().add_stitch_beside(true);
        assert!(h.state().status.contains("last needle point"), "{}", h.state().status);
        assert_eq!(points(&mut h), runs, "nothing added");
        h.state_mut().path_edit.selected.clear();
        assert_eq!(h.state_mut().stitch_points_beside(), (false, false));
    }

    #[test]
    fn needle_points_are_added_taken_out_and_nudged() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let before: usize = points(&mut h).iter().map(Vec::len).sum();
        let under = sewn(&h, i).iter().map(Vec::len).sum::<usize>() - before;
        // A click on one picks it; Delete takes it out.
        let (s, k, q) = lone_point(&mut h);
        let at = on_screen(&h, q);
        click(&mut h, at);
        assert_eq!(h.state().path_edit.selected, vec![(s, k)]);
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        planned(&mut h);
        assert!(points(&mut h)[s][k].dist(q + P::new(5.0, 0.0)) < 0.11, "half a millimetre right");
        h.key_press(Key::Backspace);
        h.run_steps(3);
        planned(&mut h);
        let after: usize = points(&mut h).iter().map(Vec::len).sum();
        assert_eq!(after, before - 1);
        assert_eq!(sewn(&h, i).iter().map(Vec::len).sum::<usize>(), after + under);
        // The Add Anchor Point tool puts one in, on the thread between two.
        h.state_mut().set_tool(Tool::AddAnchor);
        h.run_steps(2);
        assert_eq!(h.state().stitch_edit_index(), Some(i), "a point tool: still in its stitches");
        let runs = points(&mut h);
        let (a, b) = (0..runs[0].len() - 1)
            .map(|k| (runs[0][k], runs[0][k + 1]))
            .find(|(a, b)| a.dist(*b) > 15.0)
            .expect("a stitch long enough to click between its ends");
        let mid = on_screen(&h, a.lerp(b, 0.5));
        h.run_steps(30);
        click(&mut h, mid);
        planned(&mut h);
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), after + 1);
        // Another tool leaves the stitches, and stays in hand.
        h.state_mut().set_tool(Tool::Select);
        h.run_steps(2);
        assert!(h.state().view_tools.stitch_edit.is_none());
        assert_eq!(h.state().tool, Tool::Select);
        assert!(h.state().doc.shapes[i].stitches.is_some(), "the edits are the object's");
    }

    #[test]
    fn the_underlay_stays_as_it_is_out_of_sight_until_its_asked_for() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let all: Vec<P> = sewn(&h, i).into_iter().flatten().collect();
        let (top, under) = on_top(&h, i);
        let top_count: usize = top.iter().map(Vec::len).sum();
        assert_eq!(top_count + under, all.len());
        assert_eq!(points(&mut h), top);
        let under_as_planned: Vec<P> = {
            let marked = h.state().design.shape_stitches_marked(i);
            marked
                .iter()
                .flat_map(|(run, of)| run.iter().zip(of))
                .filter(|(_, l)| **l == Layer::Underlay)
                .map(|(q, _)| *q)
                .collect()
        };

        // A point of the top stitching moved: the underlay is kept with
        // it, where it was and marked as what it is.
        let (_, _, q) = lone_point(&mut h);
        let (from, onto) = (on_screen(&h, q), on_screen(&h, q + P::new(2.0, 3.0)));
        drag(&mut h, from, onto);
        planned(&mut h);
        let text = h.state().doc.shapes[i].stitches.as_ref().unwrap().text().to_string();
        assert!(text.starts_with("u ") && text.contains(" s "), "{}", &text[..40.min(text.len())]);
        let under_kept = kept(&h, i, Layer::Underlay);
        assert_eq!(under_kept.len(), under_as_planned.len());
        for (a, b) in under_kept.iter().zip(&under_as_planned) {
            assert!(a.dist(*b) < 0.08, "{a:?} was {b:?}");
        }
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), top_count, "still out of sight");
        assert_eq!(sewn(&h, i).iter().map(Vec::len).sum::<usize>(), all.len());

        // Asked for: every needle point is there to edit, and one of the
        // underlay's nudged is still the underlay's.
        h.state_mut().show_stitch_underlay(true);
        h.run_steps(2);
        assert!(h.state().path_edit.selected.is_empty());
        let shown = points(&mut h);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].len(), all.len());
        let k = (0..shown[0].len())
            .find(|&k| shown[0][k].dist(under_kept[3]) < 1e-9)
            .expect("the underlay's points are the path's now");
        h.state_mut().path_edit.selected = vec![(0, k)];
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        planned(&mut h);
        let nudged = kept(&h, i, Layer::Underlay);
        assert_eq!(nudged.len(), under_kept.len());
        assert!(nudged[3].dist(under_kept[3] + P::new(5.0, 0.0)) < 0.11, "{:?}", nudged[3]);
        // One taken out of the underlay: one fewer of it, the top as it was.
        h.key_press(Key::Backspace);
        h.run_steps(3);
        planned(&mut h);
        assert_eq!(kept(&h, i, Layer::Underlay).len(), under_kept.len() - 1);
        assert_eq!(kept(&h, i, Layer::Top).len(), top_count);

        // And out of sight again.
        h.state_mut().show_stitch_underlay(false);
        h.run_steps(2);
        assert_eq!(points(&mut h).iter().map(Vec::len).sum::<usize>(), top_count);
        // Saved and read back, each point is still what it was.
        let svg = h.state().doc.to_svg().unwrap();
        let again = zigzag::document::Document::from_svg(&svg, "t", None).unwrap();
        let j = again.shapes.iter().position(|s| s.id.starts_with("right")).unwrap();
        let e = again.shapes[j].stitches.as_ref().expect("read back");
        let under_again = e.layers().iter().flatten().filter(|l| **l == Layer::Underlay).count();
        assert_eq!(under_again, under_kept.len() - 1);
    }

    /// What a point tool made of the stitches handed out, put back among
    /// the ones that weren't.
    #[test]
    fn edited_top_stitches_go_back_in_among_the_ones_out_of_sight() {
        use Layer::{Top, Travel, Underlay};
        let at = |x: f64| P::new(x, 0.0);
        // One run: underlay, a stretch on top, thread carried on, another
        // stretch on top; and a second run that's all on top.
        let of0 = vec![Underlay, Underlay, Underlay, Top, Top, Top, Top, Travel, Travel, Top, Top, Top];
        let runs = vec![(0..12).map(|k| at(k as f64 * 10.0)).collect::<Vec<P>>(), vec![at(200.0), at(210.0)]];
        let layers = vec![of0.clone(), vec![Top, Top]];
        let shown = Shown::new(runs.clone(), layers.clone(), Vec::new(), false);
        assert!(shown.under);
        assert_eq!(shown.sections, vec![(0, 3, 7), (0, 9, 12), (1, 0, 2)]);
        let line = |pts: &[P]| SubPath {
            anchors: pts.iter().copied().map(Anchor::corner).collect(),
            closed: false,
        };
        // As handed out: as they were.
        assert_eq!(shown.with(&shown.path), Some((runs.clone(), layers.clone())));
        // A point moved, one added after it and one taken out further on.
        let mut path: BezPath = (*shown.path).clone();
        path[0].anchors[1].p = P::new(41.0, 7.0);
        path[0].anchors.insert(2, Anchor::corner(P::new(45.0, 3.0)));
        path[1].anchors.remove(1);
        let (r, l) = shown.with(&path).unwrap();
        assert_eq!(r[0].len(), 12);
        assert_eq!(r[0][..3], runs[0][..3], "the underlay as it was");
        assert_eq!(r[0][3..8], [at(30.0), P::new(41.0, 7.0), P::new(45.0, 3.0), at(50.0), at(60.0)]);
        assert_eq!(r[0][8..], [at(70.0), at(80.0), at(90.0), at(110.0)]);
        assert_eq!(l[0], [vec![Underlay; 3], vec![Top; 5], vec![Travel; 2], vec![Top; 2]].concat());
        assert_eq!((&r[1], &l[1]), (&runs[1], &layers[1]));
        // A whole stretch taken out (the tools drop a line left with one
        // point): what was either side of it is still there.
        let path: BezPath = vec![line(&runs[0][9..12]), line(&runs[1])];
        let (r, l) = shown.with(&path).unwrap();
        assert_eq!(r[0], [&runs[0][..3], &runs[0][7..]].concat());
        assert_eq!(l[0], [vec![Underlay; 3], vec![Travel; 2], vec![Top; 3]].concat());
        assert_eq!(r[1], runs[1]);
        // The last run taken out whole, and a point of the first stretch.
        let path: BezPath = vec![line(&[at(30.0), at(50.0), at(60.0)]), line(&runs[0][9..12])];
        let (r, _) = shown.with(&path).unwrap();
        assert_eq!(r[0].len(), 11);
        assert!(r[1].is_empty());
        // Not these stitches at all: nothing to keep.
        let path: BezPath = vec![line(&[at(1.0), at(2.0)])];
        assert_eq!(shown.with(&path), None);

        // All of them asked for: a line a run, and each point edited is
        // still of what it was; one added is of what the one before it is.
        let shown = Shown::new(runs.clone(), layers.clone(), Vec::new(), true);
        assert_eq!(shown.sections, vec![(0, 0, 12), (1, 0, 2)]);
        // (One thing at a time, as the tools do it.)
        let mut path: BezPath = (*shown.path).clone();
        path[0].anchors[1].p = P::new(11.0, 5.0);
        let (r, l) = shown.with(&path).unwrap();
        assert_eq!((r[0][1], &l[0]), (P::new(11.0, 5.0), &of0));
        let mut path: BezPath = (*shown.path).clone();
        path[0].anchors.insert(2, Anchor::corner(P::new(15.0, 5.0)));
        let (r, l) = shown.with(&path).unwrap();
        assert_eq!(r[0].len(), 13);
        assert_eq!(l[0], [vec![Underlay; 4], vec![Top; 4], vec![Travel; 2], vec![Top; 3]].concat());
        let mut path: BezPath = (*shown.path).clone();
        path[0].anchors.remove(7);
        path[0].anchors.remove(0);
        let (r, l) = shown.with(&path).unwrap();
        assert_eq!(r[0].len(), 10);
        assert_eq!(l[0], [vec![Underlay; 2], vec![Top; 4], vec![Travel; 1], vec![Top; 3]].concat());
        // Nothing but top stitching: there's nothing to ask for.
        let plain = Shown::new(vec![runs[1].clone()], Vec::new(), Vec::new(), false);
        assert!(!plain.under);
        assert_eq!(plain.sections, vec![(0, 0, 2)]);
    }

    #[test]
    fn nothing_else_is_picked_up_while_an_objects_stitches_are_edited() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        // A click on the other object, and one on the open canvas.
        let other = crate::app::shape_bounds(&h.state().doc.shapes[1 - i]).center();
        let at = on_screen(&h, other);
        click(&mut h, at);
        assert_eq!(h.state().sel_index(), Some(i));
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        let b = crate::app::shape_bounds(&h.state().doc.shapes[i]);
        let off = on_screen(&h, P::new(b.max.x + 30.0, b.max.y + 30.0));
        h.run_steps(30);
        click(&mut h, off);
        assert_eq!(h.state().stitch_edit_index(), Some(i));
        // A drag from inside it, between its stitches, doesn't move it.
        let was = b.center();
        let inside = on_screen(&h, was);
        h.run_steps(30);
        drag(&mut h, inside, inside + Vec2::new(40.0, 25.0));
        let now = crate::app::shape_bounds(&h.state().doc.shapes[i]).center();
        assert!(now.dist(was) < 1e-6, "{now:?}");
        // The Lasso picks among its needle points.
        h.state_mut().set_tool(Tool::Lasso);
        h.run_steps(2);
        let (lo, hi) = (on_screen(&h, b.min), on_screen(&h, b.max));
        let mid = lo + (hi - lo) * 0.5;
        let ring = [
            lo + Vec2::new(-10.0, -10.0),
            Pos2::new(mid.x, lo.y - 10.0),
            Pos2::new(mid.x, hi.y + 10.0),
            Pos2::new(lo.x - 10.0, hi.y + 10.0),
        ];
        h.hover_at(ring[0]);
        h.run_steps(1);
        h.drag_at(ring[0]);
        h.run_steps(1);
        for p in &ring[1..] {
            h.hover_at(*p);
            h.run_steps(1);
        }
        h.drop_at(ring[3]);
        h.run_steps(3);
        let all: usize = points(&mut h).iter().map(Vec::len).sum();
        let picked = h.state().path_edit.selected.len();
        assert!(picked > all / 4 && picked < all * 3 / 4, "{picked} of {all}");
        assert_eq!(h.state().sel_index(), Some(i));
        assert_eq!(h.state().stitch_edit_index(), Some(i));
    }

    #[test]
    fn a_stitch_setting_or_the_outline_changed_makes_the_stitches_again() {
        let (mut h, i) = studio();
        let own = sewn(&h, i);
        let edit = |h: &mut Harness<'_, Studio>| {
            h.state_mut().run_action(Action::EditStitches);
            h.run_steps(3);
            let (_, _, q) = lone_point(h);
            let (from, onto) = (on_screen(h, q), on_screen(h, q + P::new(3.0, -4.0)));
            h.run_steps(30);
            drag(h, from, onto);
            planned(h);
            assert!(h.state().doc.shapes[i].stitches.is_some());
            h.key_press(Key::Escape);
            h.run_steps(2);
            h.key_press(Key::Escape);
            h.run_steps(2);
            assert!(h.state().view_tools.stitch_edit.is_none());
            h.state_mut().set_selection(&[i]);
            h.run_steps(2);
        };
        // Moved: its edits go with it.
        edit(&mut h);
        let kept = h.state().doc.shapes[i].stitches.clone();
        h.state_mut()
            .structural(|d| d.transform(&[i], [1.0, 0.0, 0.0, 1.0, 0.0, 30.0]))
            .unwrap();
        assert_eq!(h.state().doc.shapes[i].stitches, kept);
        // Its thread: no stitch of it changes.
        let set = |h: &mut Harness<'_, Studio>, what: serde_json::Value| {
            let mut args = json!({ "object": "right" });
            args.as_object_mut().unwrap().extend(what.as_object().unwrap().clone());
            let r = h.state_mut().run_tool("set_object", &args);
            assert!(!r.is_error, "{what}");
            h.run_steps(3);
        };
        set(&mut h, json!({ "color": "#0000c8" }));
        assert_eq!(h.state().doc.shapes[i].color, [0, 0, 200]);
        assert_eq!(h.state().doc.shapes[i].stitches, kept);
        // (An agent is told they're there before it changes anything.)
        let listed = h.state_mut().run_tool("get_design", &json!({}));
        assert!(
            listed.content.iter().any(|c| matches!(c, crate::mcp::Content::Text(t) if t.contains("stitches_edited_by_hand"))),
            "get_design says so"
        );
        // A stitch setting: made again, and the status line says so.
        set(&mut h, json!({ "spacing_mm": 0.6 }));
        assert!(h.state().doc.shapes[i].stitches.is_none());
        assert!(h.state().status.contains("stitch edits"), "{}", h.state().status);
        // Undo brings the edits back.
        h.state_mut().apply_history(crate::app::History::Undo);
        h.run_steps(2);
        assert_eq!(h.state().doc.shapes[i].stitches, kept);
        // Discard Stitch Edits: the same, asked for.
        h.state_mut().run_action(Action::DiscardStitchEdits);
        h.run_steps(2);
        assert!(h.state().doc.shapes[i].stitches.is_none());
        planned(&mut h);
        let again = sewn(&h, i);
        assert_eq!(again.iter().map(Vec::len).sum::<usize>(), own.iter().map(Vec::len).sum::<usize>());
        // Its outline, with a point tool outside the mode.
        edit(&mut h);
        let mut path = h.state().doc.edit_path(i).unwrap();
        path[0].anchors[0].p = path[0].anchors[0].p + P::new(-10.0, -10.0);
        h.state_mut().commit_path(path, "Moved points.");
        h.run_steps(2);
        assert!(h.state().doc.shapes[i].stitches.is_none());
    }

    #[test]
    fn edited_stitches_are_saved_with_the_design_and_read_back() {
        let (mut h, i) = studio();
        h.state_mut().run_action(Action::EditStitches);
        h.run_steps(3);
        let (_, _, q) = lone_point(&mut h);
        let (from, onto) = (on_screen(&h, q), on_screen(&h, q + P::new(3.0, -4.0)));
        drag(&mut h, from, onto);
        planned(&mut h);
        let now = sewn(&h, i);
        let svg = h.state().doc.to_svg().unwrap();
        assert!(svg.contains(zigzag::edited::ATTR));
        let again = zigzag::document::Document::from_svg(&svg, "t", None).unwrap();
        let j = again.shapes.iter().position(|s| s.id.starts_with("right")).unwrap();
        assert!(again.shapes[j].stitches.is_some());
        let d = again.plan();
        let offset = again.shapes[j].origin - h.state().doc.shapes[i].origin;
        for (a, b) in d.shape_stitches(j).iter().flatten().zip(now.iter().flatten()) {
            assert!(a.dist(*b + offset) < 0.11, "{a:?} {b:?}");
        }
    }
}
