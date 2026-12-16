//! Pointer gestures and authorial overlays for outline-based satin.
use crate::editor::{
    Editor,
    tool::Tool,
    workspace::Workspace,
};
use crate::editor::{
    input::{Button, CanvasInput},
    overlay::Overlay,
};
use crate::geom::P;
use crate::params::Kind;
use crate::stitch::satin_guides::{Bead, GuideLine, SatinGuides};
use epaint::emath::{Pos2, Rect, Vec2};
use epaint::{Color32, Shape, Stroke, StrokeKind};

/// Logical screen points: the same forgiving band inside and outside an edge.
pub const OUTLINE_HIT: f32 = 22.0;
const HANDLE_HIT: f32 = 14.0;
const LINE_HIT: f32 = 10.0;
/// With Direct Selection, where the outline is there to take hold of too.
const DIRECT_HANDLE_HIT: f32 = 8.0;
const DIRECT_LINE_HIT: f32 = 6.0;
/// On a touch screen, where a finger covers what it's after: the nearest
/// of the lines within reach is the one meant.
const TOUCH_HANDLE_HIT: f32 = 22.0;
const TOUCH_LINE_HIT: f32 = 16.0;
const TOUCH_DIRECT_HANDLE_HIT: f32 = 18.0;
const TOUCH_DIRECT_LINE_HIT: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuideHit {
    End(u64, usize),
    Line(u64),
}
impl GuideHit {
    pub fn id(self) -> u64 {
        match self {
            Self::End(id, _) | Self::Line(id) => id,
        }
    }
}

#[derive(Clone, Copy)]
pub enum GuideAction {
    Swap,
    Duplicate,
    Delete,
}

#[derive(Default)]
pub struct GuideEditor {
    pub slice: bool,
    pub selected: Vec<(usize, bool, u64)>,
    pub drag: Option<GuideDrag>,
    pub hover: Option<GuideHit>,
    pub snap: Option<P>,
    /// The line of the guides that isn't used (see
    /// [`crate::design::satin_guide_unused`]), by object and revision.
    fault: std::cell::RefCell<Option<(usize, u64, Option<(bool, u64)>)>>,
    /// The direction shown on a satin that has none, by object and revision
    /// and settings (see [`Workspace::suggested_satin_guides`]).
    suggested: std::cell::RefCell<Option<Suggested>>,
    /// A separate preview so switching modes never creates divisions.
    divisions: std::cell::RefCell<Option<Suggested>>,
}

type Suggested = (usize, u64, u64, Option<std::sync::Arc<SatinGuides>>);

impl GuideEditor {
    fn select(&mut self, guide: (usize, bool, u64), extend: bool) {
        // Direct Selection can reach both kinds at once, but each command
        // edits one kind. Keep the highlight and the command in agreement.
        if !extend || self.selected.iter().any(|&(uid, slice, _)| (uid, slice) != (guide.0, guide.1)) {
            self.selected.clear();
        }
        if let Some(at) = self.selected.iter().position(|&item| item == guide) {
            self.selected.remove(at);
        } else {
            self.selected.push(guide);
        }
    }

    pub fn selected_for(&self, shape: &crate::svg::Shape) -> Vec<(bool, u64)> {
        self.selected_in(shape.uid, shape.satin_guides.as_ref())
    }

    fn selected_in(&self, owner: usize, guides: Option<&SatinGuides>) -> Vec<(bool, u64)> {
        let Some(guides) = guides else { return Vec::new() };
        self.selected
            .iter()
            .filter_map(|&(uid, slice, id)| {
                (uid == owner
                    && lines(guides, slice).iter().any(|line| line.id == id))
                .then_some((slice, id))
            })
            .collect()
    }
}

pub struct GuideDrag {
    uid: usize,
    revision: u64,
    base: SatinGuides,
    /// The columns the satin is found to be by itself, which its directions
    /// turn. None where it's parted by divisions, or too wide for any.
    columns: Vec<crate::stitch::satin::Rails>,
    /// And its parts that are filled, their rows one way each.
    filled: Vec<Vec<crate::geom::Polyline>>,
    /// `base`'s line is the one shown on a satin with none of its own.
    suggested: bool,
    slice: bool,
    hit: Option<GuideHit>,
    press: Pos2,
    at: Pos2,
    from: P,
    to: P,
    start: Bead,
    end: Bead,
}

fn lines(g: &SatinGuides, slice: bool) -> &[GuideLine] {
    if slice {
        &g.slice_lines
    } else {
        &g.angle_lines
    }
}
fn lines_mut(g: &mut SatinGuides, slice: bool) -> &mut Vec<GuideLine> {
    if slice {
        &mut g.slice_lines
    } else {
        &mut g.angle_lines
    }
}

impl GuideDrag {
    /// Drawing all the way across an initial direction replaces it. This
    /// includes the lines supplied for the two sides of a new division.
    fn drawn_anew(&self) -> bool {
        if self.slice || (!self.suggested && self.base.slice_lines.is_empty()) {
            return false;
        }
        let Some(GuideHit::End(id, k)) = self.hit else { return false };
        let Some([a, b]) = self.base.angle_lines.iter().find(|l| l.id == id).and_then(|l| self.base.line(l)) else {
            return false;
        };
        self.to.dist(if k == 0 { b } else { a }) < a.dist(b) * 0.5 && self.from.dist(self.to) > a.dist(b) * 0.5
    }

    /// `g` with the line drawn or dragged (`id`) as it is now, and the
    /// directions it's been taken over out of its way: one drawn over
    /// another takes its place, and one tilted past its neighbour does too,
    /// where all of them would be no use crossed. (Dragged back before it's
    /// let go of, they're back.) Where that's no help, as it is.
    fn beside(&self, mut g: SatinGuides, (slice, id): (bool, u64)) -> SatinGuides {
        // (Drawn where one was shown already: that one, as it's drawn now.)
        if self.suggested
            && !slice
            && (self.hit.is_none() || self.drawn_anew())
            && let Some([a, b]) = g.angle_lines.iter().find(|l| l.id == id).and_then(|l| g.line(l))
        {
            let (m, near) = (a.lerp(b, 0.5), (a.dist(b) * 0.15).max(5.0));
            let over: Vec<u64> = g
                .angle_lines
                .iter()
                .filter(|l| l.id != id && g.line(l).is_some_and(|[a, b]| a.lerp(b, 0.5).dist(m) < near))
                .map(|l| l.id)
                .collect();
            g.angle_lines.retain(|l| !over.contains(&l.id));
        }
        if !slice && !self.columns.is_empty() {
            let columns: Vec<&crate::stitch::satin::Rails> = self.columns.iter().collect();
            let over = g.crossed_by(&columns, id);
            let rows = if over.is_empty() { g.other_rows(&self.filled, id) } else { Vec::new() };
            g.angle_lines.retain(|l| !over.contains(&l.id) && !rows.contains(&l.id));
            return g;
        }
        if g.follows() {
            return g;
        }
        // (Filled, where it's no column whatever's drawn: the one way.)
        let one_way = |mut g: SatinGuides| {
            let rows = g.other_rows(&self.filled, id);
            g.angle_lines.retain(|l| !rows.contains(&l.id));
            g
        };
        if !(slice || self.suggested || self.base.follows()) {
            return one_way(g);
        }
        let middle = |g: &SatinGuides, l: &GuideLine| g.line(l).map(|[a, b]| a.lerp(b, 0.5));
        let mine = |l: &GuideLine| !slice && l.id == id;
        let at = lines(&g, slice).iter().find(|l| l.id == id).and_then(|l| middle(&g, l));
        let mut less = g.clone();
        if slice && let Some([a, b]) = g.slice_lines.iter().find(|l| l.id == id).and_then(|l| g.line(l)) {
            // (A division drawn along a direction is in its place.)
            less.angle_lines.retain(|l| {
                middle(&g, l).is_none_or(|m| crate::editor::hit::dist_to_polyline(&[a, b], false, m) > 5.0)
            });
        }
        for _ in 0..4 {
            let out = match less.fault() {
                Some((false, other)) if slice || other != id => Some(other),
                _ if slice => None,
                _ => at.and_then(|at| {
                    less.angle_lines
                        .iter()
                        .filter(|l| !mine(l))
                        .filter_map(|l| Some((l.id, middle(&less, l)?.dist(at))))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(id, _)| id)
                }),
            };
            let Some(out) = out else { break };
            less.angle_lines.retain(|l| l.id != out);
            if less.follows() {
                return less;
            }
        }
        if slice {
            // (What it's drawn along goes; each side still wants its own.)
            return less;
        }
        if self.suggested {
            less = g.clone();
            less.angle_lines.retain(mine);
            if less.follows() {
                return less;
            }
        }
        one_way(g)
    }

    fn preview(&self) -> SatinGuides {
        let mut g = self.base.clone();
        if self.drawn_anew() {
            // (From where it was pressed, the same way round as the line
            // it's in place of.)
            let mut ends = [self.from, self.to];
            let id = self.hit.map(GuideHit::id);
            let was = g.angle_lines.iter().find(|l| Some(l.id) == id).and_then(|l| g.line(l));
            if g.angle_lines.len() > 1
                && was.is_some_and(|[a, b]| (b - a).dot(self.to - self.from) < 0.0)
            {
                ends.swap(0, 1);
            }
            g.angle_lines.retain(|l| Some(l.id) != id);
            let id = g.add(false, ends.map(Bead::free));
            return self.beside(g, (false, id));
        }
        match self.hit {
            Some(GuideHit::End(id, k)) => {
                if let Some(l) = lines_mut(&mut g, self.slice)
                    .iter_mut()
                    .find(|l| l.id == id)
                {
                    if !self.slice
                        && let Some(points) = self.base.line(l)
                    {
                        l.beads = points.map(Bead::free);
                    }
                    l.beads[k] = self.end;
                }
            }
            Some(GuideHit::Line(id)) => {
                if let Some(l) = lines(&self.base, self.slice).iter().find(|l| l.id == id) {
                    let delta = self.to - self.from;
                    let beads = l.beads.map(|b| {
                        self.base
                            .point(b)
                            .and_then(|p| {
                                if self.slice {
                                    self.base.nearest(p + delta).map(|(bead, _)| bead)
                                } else {
                                    Some(Bead::free(p + delta))
                                }
                            })
                            .unwrap_or(b)
                    });
                    if let Some(l) = lines_mut(&mut g, self.slice)
                        .iter_mut()
                        .find(|l| l.id == id)
                    {
                        l.beads = beads;
                    }
                }
            }
            None => {
                let mut beads = [self.start, self.end];
                // Reverse drawing gestures should not silently make crossed
                // correspondences. Keep the orientation of the nearest guide.
                if !self.slice
                    && let Some([a, b]) = g
                        .point(beads[0])
                        .zip(g.point(beads[1]))
                        .map(|(a, b)| [a, b])
                {
                    let mid = a.lerp(b, 0.5);
                    let nearest = g
                        .angle_lines
                        .iter()
                        .filter_map(|l| g.line(l))
                        .min_by(|p, q| {
                            p[0].lerp(p[1], 0.5)
                                .dist(mid)
                                .total_cmp(&q[0].lerp(q[1], 0.5).dist(mid))
                        });
                    if nearest.is_some_and(|p| (b - a).dot(p[1] - p[0]) < 0.0) {
                        beads.swap(0, 1);
                    }
                }
                let id = g.add(self.slice, beads);
                g = self.beside(g, (self.slice, id));
            }
        }
        match self.hit {
            Some(hit) if !self.slice => self.beside(g, (false, hit.id())),
            _ => g,
        }
    }
}

impl Workspace {
    pub fn selected_satin_guides(&self, ed: &Editor) -> Option<usize> {
        ed.sel_index().filter(|&i| {
            ed.doc.shapes[i].params.kind == Some(Kind::Satin)
                && ed.doc.shapes[i].part == crate::svg::Part::Fill
                && matches!(ed.doc.shapes[i].geometry, crate::svg::Geometry::Fill { .. })
                && !ed.doc.shapes[i].params.is_border()
                && !ed.doc.shapes[i].params.hidden()
                // (Text's outline is its letters', made afresh as it's typed.)
                && !ed.doc.is_lettering(i)
        })
    }

    pub fn active_satin_guide_tool(&self, ed: &Editor, i: usize) -> Option<bool> {
        (self.tool == Tool::Angle
            && self.borrowed.is_none()
            && self.selected_satin_guides(ed) == Some(i))
        .then_some(self.satin_guides.slice)
    }

    /// One more stitch direction on satin `i`, where it's furthest from the
    /// ones shown, picked to drag. False where there's no telling where it
    /// would go (it can't be sewn along what it has): it's to be drawn.
    pub fn add_satin_direction(&mut self, ed: &mut Editor, i: usize) -> bool {
        self.insert_satin_direction(ed, i, None)
    }

    fn insert_satin_direction(&mut self, ed: &mut Editor, i: usize, at: Option<P>) -> bool {
        let shown = self.suggested_satin_guides(ed, i);
        let Some((g, id)) = shown
            .as_deref()
            .or(ed.doc.shapes[i].satin_guides.as_ref())
            .and_then(|g| ed.doc.insert_satin_direction(i, g, at))
        else {
            return false;
        };
        let uid = ed.doc.shapes[i].uid;
        match self.structural(ed, |d| d.set_satin_guides(i, g)) {
            Ok(()) => self.satin_guides.selected = vec![(uid, false, id)],
            Err(e) => self.status = e.to_string(),
        }
        true
    }

    /// Satin `i` sewn as ZigZag would again: its directions and divisions
    /// taken off.
    pub fn reset_satin_guides(&mut self, ed: &mut Editor, i: usize) {
        let Some(mut g) = ed.doc.shapes[i].satin_guides.clone() else { return };
        g.angle_lines.clear();
        g.slice_lines.clear();
        g.hide_joins = false;
        g.unread = None;
        g.invalid = false;
        self.satin_guides.selected.clear();
        self.satin_guides.drag = None;
        if let Err(e) = self.structural(ed, |d| d.set_satin_guides(i, g)) {
            self.status = e.to_string();
        }
    }

    /// Why the selected satin isn't sewn along its guides, with the tools
    /// that edit them: what the plan said (see
    /// [`crate::checks::SAID_SATIN_GUIDES`]).
    pub fn satin_guides_unused<'a>(&self, ed: &'a Editor) -> Option<&'a str> {
        let i = self.selected_satin_guides(ed).filter(|&i| {
            self.active_satin_guide_tool(ed, i).is_some()
                || (self.tool == Tool::Direct && self.satin_guides_visible(ed, i, false))
        })?;
        if ed.dirty || ed.planner.pending || ed.design.per_shape.len() != ed.doc.shapes.len() {
            return None;
        }
        ed.design.notes.iter().find_map(|(at, note)| {
            (*at == i).then(|| note.strip_prefix(crate::checks::SAID_SATIN_GUIDES))??.strip_prefix(": ")
        })
    }

    /// The line that's why, if it's one of them.
    fn satin_guide_fault(&self, ed: &Editor, i: usize) -> Option<(bool, u64)> {
        self.satin_guides_unused(ed)?;
        let s = &ed.doc.shapes[i];
        let (uid, rev) = (s.uid, ed.doc.rev());
        let mut kept = self.satin_guides.fault.borrow_mut();
        if !kept.is_some_and(|k| (k.0, k.1) == (uid, rev)) {
            *kept = Some((uid, rev, crate::design::satin_guide_unused(s)));
        }
        kept.and_then(|k| k.2)
    }

    /// The direction shown on the selected satin while it has none of its
    /// own, to take hold of as a fill's is (an angle is a line on it from
    /// the start). It's the satin's once it's moved; till then it's sewn as
    /// it was.
    pub fn suggested_satin_guides(&self, ed: &Editor, i: usize) -> Option<std::sync::Arc<SatinGuides>> {
        // (Not while the shape is being dragged or reshaped.)
        if self.drag.is_some()
            || self.path_edit.drag.is_some()
            || self.view_tools.stitch_edit.is_some()
            || self.selected_satin_guides(ed) != Some(i)
            || ed.sel_indices().len() != 1
        {
            return None;
        }
        let s = &ed.doc.shapes[i];
        if s.stitches.is_some()
            || s.satin_guides.as_ref().is_some_and(|g| {
                g.invalid || g.unread.is_some() || !g.angle_lines.is_empty() || !g.slice_lines.is_empty()
            })
        {
            return None;
        }
        let (uid, rev) = (s.uid, ed.doc.rev());
        let set = {
            use std::hash::Hasher;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.params.hash_canonical(&mut h);
            h.finish()
        };
        let mut kept = self.satin_guides.suggested.borrow_mut();
        let same = kept.as_ref().is_some_and(|k| (k.0, k.1) == (uid, rev));
        // (They come from the satin's columns, which the plan finds: not
        // before it has, see `satin_info_shown`. Till then, as they were.)
        if ed.dirty || ed.planner.pending {
            return kept.as_ref().filter(|_| same).and_then(|k| k.3.clone());
        }
        if !same || kept.as_ref().is_some_and(|k| k.2 != set) {
            *kept = Some((uid, rev, set, ed.doc.suggested_satin_guides(i).map(std::sync::Arc::new)));
        }
        kept.as_ref().and_then(|k| k.3.clone())
    }

    /// The two selection arrows can take up a visible division directly.
    /// Leave the needle points, outline edits and borrowed tools alone.
    fn selects_divisions(&self, ed: &Editor, i: usize) -> bool {
        matches!(self.tool, Tool::Select | Tool::Direct)
            && self.window().edit_direction && !self.shows_shapes()
            && self.borrowed.is_none() && self.view_tools.stitch_edit.is_none()
            && self.drag.is_none() && self.path_edit.drag.is_none()
            && !(self.tool == Tool::Direct && self.path_edit.lines_away)
            && self.selected_satin_guides(ed) == Some(i)
            && ed.sel_indices().len() == 1
            && ed.doc.shapes[i].stitches.is_none()
            && ed.doc.shapes[i].satin_guides.as_ref().is_none_or(|g| !g.invalid && g.unread.is_none())
    }

    /// Offer internal column joins as handles, without changing the SVG.
    /// The same cached guides drive drawing, hit testing and the toolbar.
    pub fn division_preview(&self, ed: &Editor, i: usize) -> Option<std::sync::Arc<SatinGuides>> {
        let s = &ed.doc.shapes[i];
        if !(self.selects_divisions(ed, i) || self.active_satin_guide_tool(ed, i).is_some())
            || s.stitches.is_some()
            || s.satin_guides.as_ref().is_some_and(|g| g.invalid || g.unread.is_some() || g.hide_joins || !g.slice_lines.is_empty())
        {
            return None;
        }
        let mut kept = self.satin_guides.divisions.borrow_mut();
        let (uid, rev) = (s.uid, ed.doc.rev());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.params.hash_canonical(&mut h);
        let key = std::hash::Hasher::finish(&h);
        if let Some((owner, revision, set, guides)) = &*kept
            && (*owner, *revision, *set) == (uid, rev, key)
        {
            return guides.clone();
        }
        if ed.dirty || ed.planner.pending {
            return None;
        }
        let mut g = self.suggested_satin_guides(ed, i).as_deref().cloned()
            .or_else(|| s.satin_guides.clone())
            .or_else(|| ed.doc.satin_guide_outline(i).ok())?;
        let (columns, _) = crate::design::satin_columns_found(s);
        g.suggest_divisions(&columns);
        let result = (!g.slice_lines.is_empty()).then(|| std::sync::Arc::new(g));
        *kept = Some((uid, rev, key, result.clone()));
        result
    }

    /// Resolve overlaps before starting a gesture. Direct Selection can
    /// move an anchor under a diamond with Alt, or by touch when there is
    /// no modifier key. Select can always take up the diamond itself.
    fn guide_target(
        &self, ed: &Editor, i: usize, rect: Rect, at: Pos2, slice: bool, anchor_tol: Option<f64>,
    ) -> bool {
        if slice && !self.selects_divisions(ed, i) {
            return false;
        }
        let shown = if slice { self.division_preview(ed, i) } else { self.suggested_satin_guides(ed, i) };
        let Some(g) = shown.as_deref().or(ed.doc.shapes[i].satin_guides.as_ref()) else { return false };
        let Some(hit) = self.satin_guide_hit(g, rect, at, slice) else { return false };
        if slice && !self.window().touch {
            return true;
        }
        let q = self.view.to_design(rect, at);
        let end = match hit {
            GuideHit::End(id, k) => lines(g, slice).iter().find(|l| l.id == id)
                .and_then(|l| g.line(l)).map(|p| p[k].dist(q)),
            GuideHit::Line(_) => None,
        };
        if self.window().touch
            && let Some((_, d)) = self.corner_near(ed, q)
            && end.is_none_or(|e| d < e)
        {
            return false;
        }
        if let Some(tol) = anchor_tol
            && let Some((s, k)) = crate::bezier::hit_anchor(&g.outline, q, tol)
        {
            let d = g.outline[s].anchors[k].p.dist(q);
            return end.is_some_and(|e| if slice { e + 1e-6 < d } else { e <= d });
        }
        true
    }

    /// Enter the editor on press so the gesture that finds the join can
    /// move it too. Waiting for double-click would open Edit Stitches.
    pub(super) fn take_up_division(&mut self, ed: &mut Editor, input: &CanvasInput, rect: Rect) {
        let Some(i) = self.selected_satin_guides(ed) else { return };
        let press = input.buttons[Button::Primary.at()].pressed || input.drag_started_by(Button::Primary);
        let Some(at) = (if press { input.press_origin.or(input.interact_pointer_pos()) } else { input.hover_pos() })
        else { return };
        if !self.guide_target(ed, i, rect, at, true, None) || self.handle_at(ed, rect, at).is_some() {
            return;
        }
        if press && input.hovered() {
            self.change_tool(ed, Tool::Angle);
            self.satin_guides.slice = true;
            self.satin_guides.selected.clear();
        } else {
            self.system_cursor = Some(crate::editor::workspace::SystemCursor::Grab);
        }
    }

    /// The satin whose stitch directions Direct Selection has to take hold
    /// of, as it has a fill's direction line: not while points of the
    /// outline are picked, with View › Editable Stitch Direction off or in
    /// the Shapes view (see `Workspace::with_line`).
    pub fn direct_satin_guides(&self, ed: &Editor) -> Option<usize> {
        (self.tool == Tool::Direct
            && self.borrowed.is_none()
            && self.window().edit_direction
            && self.view_tools.stitch_edit.is_none()
            && ed.sel_indices().len() == 1)
            .then(|| self.selected_satin_guides(ed))
            .flatten()
            .filter(|&i| {
                (self.satin_guides_visible(ed, i, false) || self.satin_guides_visible(ed, i, true))
                    && ed.doc.shapes[i].satin_guides.as_ref().is_none_or(|g| !g.invalid)
            })
    }

    /// The guides of object `i` picked to act on (its lines, not the
    /// object) in the Angle tool or with Direct Selection.
    pub fn picked_satin_guides(&self, ed: &Editor, i: usize) -> Vec<(bool, u64)> {
        let slice = match self.active_satin_guide_tool(ed, i) {
            Some(slice) => slice,
            None if self.direct_satin_guides(ed) == Some(i) => self.satin_guides.selected.iter()
                .any(|&(uid, division, _)| division && uid == ed.doc.shapes[i].uid),
            None => return Vec::new(),
        };
        let shape = &ed.doc.shapes[i];
        if !self.satin_guides.selected.iter().any(|&(uid, _, _)| uid == shape.uid) {
            return Vec::new();
        }
        // Resolve a highlighted line against the same set the canvas draws.
        // Merely selecting a suggestion must leave the document alone.
        let shown = if slice { self.division_preview(ed, i) } else { self.suggested_satin_guides(ed, i) };
        let mut picked = match shown {
            Some(g) => self.satin_guides.selected_in(shape.uid, Some(&g)),
            None => self.satin_guides.selected_for(shape),
        };
        picked.retain(|g| g.0 == slice);
        picked
    }

    pub fn satin_guides_visible(&self, ed: &Editor, i: usize, slice: bool) -> bool {
        if self.view_tools.stitch_edit.is_some() {
            return false;
        }
        if slice && self.selects_divisions(ed, i) {
            return self.division_preview(ed, i).is_some()
                || ed.doc.shapes[i].satin_guides.as_ref().is_some_and(|g| !g.slice_lines.is_empty());
        }
        if self.selected_satin_guides(ed) != Some(i)
            || (ed.doc.shapes[i].satin_guides.is_none()
                && (slice || self.suggested_satin_guides(ed, i).is_none()))
        {
            return false;
        }
        // (Out of the way as a fill's line is: see `angle_indicator`.)
        if self.tool != Tool::Angle
            && (self.shows_shapes() || (self.tool == Tool::Direct && self.path_edit.lines_away))
        {
            return false;
        }
        match self.active_satin_guide_tool(ed, i) {
            Some(active_slice) => active_slice == slice,
            None => !slice,
        }
    }

    pub(super) fn satin_guide_hit(
        &self,
        g: &SatinGuides,
        rect: Rect,
        at: Pos2,
        slice: bool,
    ) -> Option<GuideHit> {
        let touch = self.window().touch;
        let (handle_hit, line_hit) = match matches!(self.tool, Tool::Direct | Tool::Select) {
            true if touch => (TOUCH_DIRECT_HANDLE_HIT, TOUCH_DIRECT_LINE_HIT),
            true => (DIRECT_HANDLE_HIT, DIRECT_LINE_HIT),
            false if touch => (TOUCH_HANDLE_HIT, TOUCH_LINE_HIT),
            false => (HANDLE_HIT, LINE_HIT),
        };
        let own = lines(g, slice);
        let mut ends = Vec::new();
        let mut bodies = Vec::new();
        for l in own {
            let Some(p) = g.line(l).map(|p| p.map(|q| self.view.to_screen(rect, q))) else {
                continue;
            };
            for (k, &end) in p.iter().enumerate() {
                let distance = end.distance(at);
                if distance <= handle_hit {
                    ends.push((distance, GuideHit::End(l.id, k)));
                }
            }
            let d = p[1] - p[0];
            let t = if d.length_sq() > 0.0 {
                ((at - p[0]).dot(d) / d.length_sq()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = at.distance(p[0] + d * t);
            // Even a narrow column has a draggable middle. A large endpoint
            // capture radius must not consume its entire direction line.
            let length = d.length();
            let end_zone = handle_hit.min(length * 0.25);
            if t * length >= end_zone && (1.0 - t) * length >= end_zone && distance <= line_hit {
                bodies.push((distance, GuideHit::Line(l.id)));
            }
        }
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        bodies.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(&(distance, hit)) = ends.first()
            && distance <= 5.0
        {
            return Some(hit);
        }
        bodies.first().or_else(|| ends.first()).map(|&(_, hit)| hit)
    }

    pub fn change_satin_guides(
        &mut self,
        ed: &mut Editor,
        i: usize,
        targets: &[(bool, u64)],
        action: GuideAction,
    ) {
        let shape = &ed.doc.shapes[i];
        let uid = shape.uid;
        if targets.is_empty() {
            return;
        }
        // Resolve the same IDs as hit testing. Editing a direction alone
        // must never turn the suggested joins into authored divisions.
        let divisions = targets.iter().any(|&(slice, _)| slice);
        let preview = if divisions { self.division_preview(ed, i) } else { None };
        let automatic = preview.is_some();
        let shown = preview.or_else(|| self.suggested_satin_guides(ed, i));
        let Some(base) = shown.as_deref().or(shape.satin_guides.as_ref()) else {
            return;
        };
        let mut g = base.clone();
        let mut next_selection = Vec::new();
        // Resolve legacy directions attached to a division before removing
        // any divisions, while both endpoints can still be looked up.
        if matches!(action, GuideAction::Delete) {
            let mut angles = std::mem::take(&mut g.angle_lines);
            for line in &mut angles {
                if line
                    .beads
                    .iter()
                    .any(|b| b.slice.is_some_and(|id| targets.contains(&(true, id))))
                    && let Some(points) = g.line(line)
                {
                    line.beads = points.map(Bead::free);
                }
            }
            g.angle_lines = angles;
        }
        for &(slice, id) in targets {
            let Some(at) = lines(&g, slice).iter().position(|line| line.id == id) else {
                continue;
            };
            match action {
                GuideAction::Swap => {
                    lines_mut(&mut g, slice)[at].beads.swap(0, 1);
                    next_selection.push((uid, slice, id));
                }
                GuideAction::Delete => {
                    lines_mut(&mut g, slice).remove(at);
                }
                GuideAction::Duplicate => {
                    let original = &lines(&g, slice)[at];
                    // A copy on the same boundary would invalidate the
                    // whole column. Try both sides before giving up.
                    let mut beads = (!slice).then_some(original.beads);
                    if let Some([a, b]) = g.line(original) {
                        let d = b - a;
                        if d.len() > 1e-6 {
                            let offset = 12.0 * 10.0 / self.view.scale.max(1.0) as f64;
                            let offset = if slice { offset.max(3.0) } else { offset };
                            let delta = P::new(-d.y, d.x) * (offset / d.len());
                            for sign in [1.0, -1.0] {
                                let shifted = [a, b].map(|p| {
                                    let q = p + delta * sign;
                                    if slice {
                                        g.nearest(q).map(|(bead, _)| bead)
                                    } else {
                                        Some(Bead::free(q))
                                    }
                                });
                                let [Some(first), Some(last)] = shifted else {
                                    continue;
                                };
                                let shifted = [first, last];
                                if shifted.iter().zip([a, b]).all(|(&x, y)| {
                                    g.point(x).is_some_and(|p| p.dist(y) > 0.6)
                                }) && (!slice || g.divides(shifted)) {
                                    beads = Some(shifted);
                                    break;
                                }
                            }
                        }
                    }
                    let Some(beads) = beads else {
                        self.invalid_division();
                        return;
                    };
                    let id = g.add(slice, beads);
                    next_selection.push((uid, slice, id));
                }
            }
        }
        if base == &g {
            return;
        }
        if divisions && g.slice_lines.is_empty() && automatic {
            // Otherwise deleting the last preview immediately suggests it again.
            g.hide_joins = true;
        } else if divisions && !g.slice_lines.is_empty()
            && (automatic || matches!(action, GuideAction::Duplicate))
        {
            let rails: Vec<_> = crate::design::satin_rails(shape).into_iter().flatten().collect();
            if let Err(why) = g.complete_divisions(&rails)
                && matches!(action, GuideAction::Duplicate)
            {
                self.status = crate::issue_text::shown(&why.message).into_owned();
                return;
            }
        }
        self.satin_guides.drag = None;
        match self.structural(ed, |d| d.set_satin_guides(i, g)) {
            Ok(()) => self.satin_guides.selected = next_selection,
            Err(e) => self.status = e.to_string(),
        }
    }

    pub fn satin_guide_canvas(
        &mut self,
        ed: &mut Editor,
        input: &CanvasInput,
        rect: Rect,
        pan: bool,
    ) {
        // (Direct Selection's were seen to before the outline's: see
        // `satin_guide_direct`.)
        if self.tool == Tool::Direct && !pan && self.direct_satin_guides(ed).is_some() {
            return;
        }
        self.satin_guides.hover = None;
        self.satin_guides.snap = None;
        let Some(i) = self.selected_satin_guides(ed) else {
            self.satin_guides.drag = None;
            return;
        };
        if self.tool != Tool::Angle || pan || input.escape {
            self.satin_guides.drag = None;
            return;
        }
        self.satin_guide_gesture(ed, input, rect, i, self.satin_guides.slice);
    }

    /// Direct Selection on the selected satin's stitch directions: an end
    /// or a line dragged where it is, as a fill's direction line is. True
    /// when the pointer is theirs this frame, and not the outline's.
    /// (Drawing a new one is the Angle tool's: a double-click on one
    /// takes that up.)
    pub fn satin_guide_direct(
        &mut self,
        ed: &mut Editor,
        input: &CanvasInput,
        rect: Rect,
        tol: f64,
    ) -> bool {
        let Some(i) = self.direct_satin_guides(ed).filter(|_| !input.escape) else {
            // (The rest of a drag called off is nobody's.)
            return self.tool == Tool::Direct && self.satin_guides.drag.take().is_some();
        };
        if self.path_edit.drag.is_some() || self.drag.is_some() {
            return false;
        }
        let at = input.press_origin.or(input.interact_pointer_pos()).or_else(|| input.hover_pos());
        // Stay with the control we took hold of as it moves away from the pointer.
        let division = self.satin_guides.drag.as_ref().map_or_else(|| {
            at.is_some_and(|at| self.guide_target(ed, i, rect, at, true, Some(tol)))
        }, |drag| drag.slice);
        if division {
            if input.mods.alt && self.satin_guides.drag.is_none() {
                self.satin_guides.hover = None;
                self.satin_guides.selected.clear();
                return false;
            }
            if input.double_clicked() {
                self.satin_guides.drag = None;
                self.satin_guides.slice = true;
                self.request_tool(Tool::Angle);
            } else {
                self.hint(crate::i18n::tr("Drag a diamond to move the join · Option/Alt-drag to reshape the outline"));
                self.satin_guide_gesture(ed, input, rect, i, true);
            }
            return true;
        }
        let hit = at.is_some_and(|at| self.guide_target(ed, i, rect, at, false, Some(tol)));
        let pressing = input.buttons[Button::Primary.at()].pressed
            || input.drag_started_by(Button::Primary)
            || input.clicked()
            || input.secondary_clicked();
        if self.satin_guides.drag.is_none() && !hit {
            self.satin_guides.hover = None;
            if pressing {
                self.satin_guides.selected.clear();
            }
            return false;
        }
        if input.double_clicked() {
            self.satin_guides.drag = None;
            self.satin_guides.slice = false;
            self.request_tool(Tool::Angle);
            return true;
        }
        self.satin_guide_gesture(ed, input, rect, i, false);
        true
    }

    fn invalid_division(&mut self) {
        self.status = crate::i18n::tr("A division goes through the shape, from one side to the other.").into();
    }

    /// Direct Selection moves existing guides of either kind. The Angle
    /// tool can also draw new ones of the chosen kind.
    fn satin_guide_gesture(
        &mut self,
        ed: &mut Editor,
        input: &CanvasInput,
        rect: Rect,
        i: usize,
        slice: bool,
    ) {
        let direct = self.tool == Tool::Direct;
        self.satin_guides.hover = None;
        self.satin_guides.snap = None;
        let uid = ed.doc.shapes[i].uid;
        self.satin_guides
            .selected
            .retain(|&(owner, _, _)| owner == uid);
        if self
            .satin_guides
            .drag
            .as_ref()
            .is_some_and(|d| d.uid != uid || d.revision != ed.doc.rev())
        {
            self.satin_guides.drag = None;
        }
        let suggested = if slice { self.division_preview(ed, i) } else { None }
            .or_else(|| self.suggested_satin_guides(ed, i));
        let saved = suggested.as_deref().or(ed.doc.shapes[i].satin_guides.as_ref());
        // The same handles and middle work before and after the first edit.
        let empty = saved.is_none() || saved.is_some_and(|g| g.invalid);
        // (The cursors a fill's line has: Direct Selection's arrow, with
        // the square beside it over a point, and the Angle tool's cross.)
        if direct {
            let over = self.satin_guides.drag.is_none()
                && input.hover_pos().zip(saved).is_some_and(|(at, g)| {
                    matches!(self.satin_guide_hit(g, rect, at, slice), Some(GuideHit::End(..)))
                });
            self.want_cursor(crate::editor::cursor::Glyph::Hollow(over));
        } else {
            self.want_cursor(crate::editor::cursor::Glyph::Cross(Some(
                crate::editor::icon::Icon::Angle,
            )));
        }
        if let Some(at) = input.hover_pos() {
            self.satin_guides.hover = saved.and_then(|g| self.satin_guide_hit(g, rect, at, slice));
            if slice && !direct {
                self.satin_guides.snap = saved
                    .and_then(|g| {
                        g.nearest(self.view.to_design(rect, at))
                            .map(|near| (g, near))
                    })
                    .filter(|(_, (_, d))| *d * self.view.scale as f64 / 10.0 <= OUTLINE_HIT as f64)
                    .and_then(|(g, (bead, _))| g.point(bead));
            }
        }
        if !direct && slice && input.hovered() && input.double_clicked() && self.satin_guides.hover.is_none()
            && let Some(at) = input.interact_pointer_pos()
        {
            self.satin_guides.drag = None;
            let Some(mut g) = saved.cloned().or_else(|| ed.doc.satin_guide_outline(i).ok()) else { return };
            let rails: Vec<_> = crate::design::satin_rails(&ed.doc.shapes[i]).into_iter().flatten().collect();
            let q = self.view.to_design(rect, at);
            if let Some(beads) = g.division_at(&rails, q) {
                let id = g.add(true, beads);
                self.commit_division(ed, i, g, id, &rails);
            } else {
                self.invalid_division();
            }
            return;
        }
        if input.secondary_clicked()
            && let Some(at) = input.interact_pointer_pos().or_else(|| input.hover_pos())
            && let Some(hit) = saved.and_then(|g| self.satin_guide_hit(g, rect, at, slice))
        {
            let guide = (uid, slice, hit.id());
            if !self.satin_guides.selected.contains(&guide) {
                self.satin_guides.select(guide, false);
            }
        }
        // Shift-click extends the selection. Wait for a drag before
        // interpreting the same modifier as an angle constraint.
        if input.mods.shift && self.satin_guides.drag.is_none()
            && (slice || !input.drag_started_by(Button::Primary))
        {
            if input.clicked()
                && let Some(at) = input.interact_pointer_pos().or_else(|| input.hover_pos())
                && let Some(g) = saved
                && let Some(hit) = self.satin_guide_hit(g, rect, at, slice)
            {
                self.satin_guides.select((uid, slice, hit.id()), true);
            }
            return;
        }
        // Capture the actual press, with drag-start as a fallback for window
        // backends that deliver the press and first move together.
        let pressed = input.buttons[Button::Primary.at()].pressed && input.hovered();
        if (pressed || input.drag_started_by(Button::Primary))
            && self.satin_guides.drag.is_none()
            && let Some(at) = input.press_origin.or(input.interact_pointer_pos())
        {
            let g = if empty && suggested.is_none() {
                ed.doc.satin_guide_outline(i).ok()
            } else {
                saved.cloned()
            };
            let Some(g) = g else { return };
            let q = self.view.to_design(rect, at);
            let hit = self.satin_guide_hit(&g, rect, at, slice);
            if direct && hit.is_none() {
                return;
            }
            let start = if slice {
                g.nearest(q)
                    .filter(|(_, d)| {
                        hit.is_some() || *d * self.view.scale as f64 / 10.0 <= OUTLINE_HIT as f64
                    })
                    .map(|(bead, _)| bead)
            } else {
                Some(Bead::free(q))
            };
            if let Some(bead) = start {
                let start = match hit {
                    Some(GuideHit::End(id, k)) => {
                        lines(&g, slice)
                            .iter()
                            .find(|l| l.id == id)
                            .unwrap()
                            .beads[k]
                    }
                    _ => bead,
                };
                self.satin_guides.selected.clear();
                if let Some(hit) = hit {
                    self.satin_guides.select((uid, slice, hit.id()), false);
                }
                let (columns, filled) = if slice || g.divided() {
                    Default::default()
                } else {
                    crate::design::satin_columns_found(&ed.doc.shapes[i])
                };
                self.satin_guides.drag = Some(GuideDrag {
                    uid,
                    revision: ed.doc.rev(),
                    base: g,
                    columns,
                    filled,
                    suggested: suggested.is_some(),
                    slice,
                    hit,
                    press: at,
                    at,
                    from: q,
                    to: q,
                    start,
                    end: start,
                });
            }
        }
        if let Some(d) = &mut self.satin_guides.drag
            && let Some(at) = input.interact_pointer_pos()
        {
            d.at = at;
            d.to = self.view.to_design(rect, at);
            if !d.slice {
                // Match Fill's 15° steps for a newly drawn direction.
                // Project along the snapped axis without reversing the line.
                if input.mods.shift && d.hit.is_none() {
                    let v = d.to - d.from;
                    let step = 15_f64.to_radians();
                    let angle = (v.y.atan2(v.x) / step).round() * step;
                    d.to = d.from + P::new(angle.cos(), angle.sin()) * v.len();
                }
                d.end = Bead::free(d.to);
            } else if let Some((b, _)) = d.base.nearest(d.to) {
                d.end = b;
            }
            self.repaint = true;
        }
        if input.buttons[Button::Primary.at()].released
            && let Some(d) = self.satin_guides.drag.take()
        {
            if d.press.distance(d.at) < 3.0 {
                // Only an empty spot on the satin in Stitch Direction.
                // A handle click just selects, and Direct keeps its own clicks.
                if !direct && !d.slice && d.hit.is_none() && input.clicked()
                    && crate::editor::hit::hit_test(std::slice::from_ref(&ed.doc.shapes[i]), d.from, 0.0).is_some()
                    && !self.insert_satin_direction(ed, i, Some(d.from))
                {
                    self.status = crate::i18n::tr("No room for a line here. Drag across the satin to set a direction.").into();
                }
                return;
            }
            let preview = d.preview();
            let changed = lines(&preview, d.slice) != lines(&d.base, d.slice);
            let span = preview
                .point(d.start)
                .zip(preview.point(d.end))
                .is_some_and(|(a, b)| a.dist(b) > 0.6);
            // (One drawn beside it all is no direction of anything.)
            let beside = !d.slice && d.hit.is_none() && !d.base.over_shape([d.from, d.to]);
            if changed && !beside && (d.hit.is_some() || span) {
                let id = d
                    .hit
                    .filter(|_| !d.drawn_anew())
                    .map(GuideHit::id)
                    .unwrap_or_else(|| lines(&preview, d.slice).last().unwrap().id);
                if d.slice {
                    let rails: Vec<_> = crate::design::satin_rails(&ed.doc.shapes[i]).into_iter().flatten().collect();
                    self.commit_division(ed, i, preview, id, &rails);
                    return;
                }
                match self.structural(ed, |doc| doc.set_satin_guides(i, preview)) {
                    Ok(()) => self.satin_guides.select((uid, d.slice, id), false),
                    Err(e) => self.status = e.to_string(),
                }
            }
        }
    }

    fn commit_division(
        &mut self, ed: &mut Editor, i: usize, mut g: SatinGuides, id: u64,
        rails: &[crate::stitch::satin::Rails],
    ) {
        let uid = ed.doc.shapes[i].uid;
        if !g.slice_lines.iter().any(|l| l.id == id && g.divides(l.beads)) {
            self.invalid_division();
            return;
        }
        // A double-click can land exactly on the initial yellow line.
        // That row is now the boundary, so neither side can use it.
        if let Some([a, b]) = g.slice_lines.iter().find(|l| l.id == id).and_then(|l| g.line(l)) {
            let along = |p| crate::editor::hit::dist_to_polyline(&[a, b], false, p) < 0.1;
            let mut angles = std::mem::take(&mut g.angle_lines);
            angles.retain(|l| g.line(l).is_none_or(|[u, v]| !along(u) || !along(v)));
            g.angle_lines = angles;
        }
        // A freehand division may need a direction from the user. Keep
        // it editable even when no existing stitch can supply that row.
        let _ = g.complete_divisions(rails);
        match self.structural(ed, |doc| doc.set_satin_guides(i, g)) {
            Ok(()) => self.satin_guides.select((uid, true, id), false),
            Err(e) => self.status = e.to_string(),
        }
    }

    pub fn draw_satin_guides(
        &self,
        ed: &Editor,
        overlay: &mut Overlay,
        rect: Rect,
        _color: Color32,
    ) {
        let Some(i) = self.selected_satin_guides(ed) else {
            return;
        };
        let s = &ed.doc.shapes[i];
        let active_tool = self.active_satin_guide_tool(ed, i);
        let direct = self.direct_satin_guides(ed) == Some(i);
        let preview = self
            .satin_guides
            .drag
            .as_ref()
            .filter(|d| d.uid == s.uid && d.revision == ed.doc.rev())
            .map(GuideDrag::preview);
        if self.view_tools.stitch_edit.is_some() {
            return;
        }
        let automatic = if active_tool == Some(false) { None } else { self.division_preview(ed, i) };
        let suggested = automatic.clone().or_else(|| self.suggested_satin_guides(ed, i));
        let Some(g) = preview.as_ref().or(suggested.as_deref()).or(s.satin_guides.as_ref()) else {
            return;
        };
        let fault = preview.is_none().then(|| self.satin_guide_fault(ed, i)).flatten();
        for (slice, own) in [(false, &g.angle_lines), (true, &g.slice_lines)] {
            let editing = active_tool == Some(slice) || (direct && (!slice || self.selects_divisions(ed, i)));
            let peer_hint = active_tool.is_some() && !editing;
            let shown = editing || peer_hint || self.satin_guides_visible(ed, i, slice);
            // (One that's at fault shows with either tool.)
            if !shown && fault.is_none_or(|f| f.0 != slice) {
                continue;
            }
            let ink = if slice {
                crate::editor::snap::MAGENTA
            } else {
                // (As a fill's direction line: the outline is blue.)
                crate::editor::tools::path_edit::LINE_COLOR
            };
            let usual = if peer_hint { ink.gamma_multiply(0.45) } else { ink };
            for l in own {
                let at_fault = fault == Some((slice, l.id));
                if !shown && !at_fault {
                    continue;
                }
                let auto = slice && automatic.as_ref().is_some_and(|g| g.slice_lines.contains(l));
                let ink = if at_fault {
                    self.look.error
                } else if auto {
                    Color32::from_rgb(200, 120, 255)
                } else {
                    usual
                };
                let Some(p) = g.line(l) else {
                    continue;
                };
                let p = p.map(|q| self.view.to_screen(rect, q));
                let selected =
                    editing && self.satin_guides.selected.contains(&(s.uid, slice, l.id));
                let hovered = editing && self.satin_guides.hover.is_some_and(|h| h.id() == l.id);
                let hot = selected || hovered;
                let stroke = Stroke::new(if hot { 2.5 } else { 1.8 }, ink);
                let halo = Stroke::new(stroke.width + 2.5, self.look.toolbar);
                if auto {
                    overlay.line_segment(p, halo);
                    overlay.line_segment(p, stroke);
                } else if slice {
                    overlay.extend(Shape::dashed_line(&p, halo, 7.0, 4.0));
                    overlay.extend(Shape::dashed_line(&p, stroke, 7.0, 4.0));
                } else {
                    // Keep the new or picked arrow easy to find among its neighbours.
                    let width = if selected { 3.0 } else if hovered { 2.5 } else { 2.0 };
                    crate::editor::draw::draw_line_arrow(overlay, &p, Stroke::new(width, ink));
                }
                // (A direction's two ends are points, as a fill's line has.)
                if editing && !slice {
                    for p in p {
                        let side = if selected { 9.0 } else { 6.0 };
                        let r = Rect::from_center_size(p, Vec2::splat(side));
                        let (fill, edge) = if selected {
                            (self.look.accent, Color32::WHITE)
                        } else {
                            (Color32::WHITE, self.look.accent)
                        };
                        overlay.rect_filled(r, 0.0, fill);
                        overlay.rect_stroke(r, 0.0, Stroke::new(1.0, edge), StrokeKind::Inside);
                    }
                }
                // A purple or magenta line is draggable even before hovering.
                if slice && (editing || self.selects_divisions(ed, i)) {
                    for (k, p) in p.into_iter().enumerate() {
                        {
                            let radius = if hot { 8.0 } else { 6.5 };
                            let points = vec![
                                p + Vec2::new(0.0, -radius),
                                p + Vec2::new(radius, 0.0),
                                p + Vec2::new(0.0, radius),
                                p + Vec2::new(-radius, 0.0),
                            ];
                            overlay.add(Shape::convex_polygon(
                                points,
                                if k == 0 { ink } else { self.look.toolbar },
                                Stroke::new(1.5, ink),
                            ));
                        }
                    }
                }
            }
        }
        if self.tool == Tool::Angle
            && self.satin_guides.drag.is_none()
            && let Some(p) = self.satin_guides.snap
        {
            let at = self.view.to_screen(rect, p);
            overlay.circle_stroke(at, 7.5, Stroke::new(1.5, self.look.accent));
        }
    }
}
