//! Point-by-point editing, Illustrator-style. The Direct Selection tool (A)
//! drags anchors, handles and segments of the selected object; with the Pen
//! tool, clicking a selected object's outline adds a point, clicking a point
//! deletes it, and Option-clicking a point turns it between corner and smooth.
//! The Pen's group also has Add Anchor Point (+), Delete Anchor Point (-) and
//! the Anchor Point tool (Shift+C).
//! Every finished edit is one undo step, written into the SVG as path data.
//!
//! A fill's direction line (the line its rows follow, see
//! `Params::guide`) is edited with the same tools while its fill is
//! selected: it's handed out as one more subpath after the outline's own,
//! and kept with the object, not in its outline, when the edit is
//! committed. (As VectorCraft's Direct Selection edits a blend's spine or
//! the path of type on a path: a path that's an object's, but not its
//! outline.) The Fill Angle tool edits the line alone.
//!
//! So is the way the thread is sewn to the selected object from the one
//! before it (its connection: see `Params::via`): one more subpath, last
//! of all, whose two ends stay where the planner has them. The first
//! change to a connection the planner made keeps it with the object.

use crate::app::{Studio, Tool};
use crate::layout::DragMods;
use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke, Vec2};
use std::rc::Rc;
use zigzag::bezier::{self, AnchorRef, BezPath, LiveCorners, SubPath};
use zigzag::geom::P;
use zigzag::params::Kind;
use zigzag::svg::Geometry;
use zigzag::{i18n::tr, tr, trn};

#[derive(Default)]
pub struct PathEdit {
    /// Outlines read from the document, by object uid: (the document
    /// revision read at, the path, or None when it can't be edited point by
    /// point). Reading one re-parses the SVG, so it's done once per change.
    outlines: std::collections::HashMap<usize, (u64, Option<Rc<BezPath>>)>,
    /// The object whose points `selected` refers to.
    pub(crate) points_of: Option<usize>,
    /// Selected anchors of that outline. With the Selection tool, the
    /// corners picked by clicking their widgets (a drag rounds just those).
    pub selected: Vec<AnchorRef>,
    pub drag: Option<PointDrag>,
    /// Show every handle of the outline (the Pen with Option held lends the
    /// Anchor Point tool, which grabs any of them).
    pub show_all: bool,
    /// The selected object's corners, for their widgets (read once per
    /// change to the document).
    corners: Option<Corners>,
    /// The document revision the Selection tool's picked corners are of:
    /// they're let go of when it changes other than by rounding them.
    picks_at: u64,
    /// Where the selected fill's direction line is among the subpaths of
    /// the path last handed out for editing (see `Studio::editable_path`).
    pub(crate) line: LineSlot,
    /// That path is the line alone (the Fill Angle tool's): the outline
    /// isn't its to change.
    pub(crate) line_only: bool,
    /// The path with its line as last put together, and what it was put
    /// together from (see `Studio::with_line`).
    with_line: Option<(LineKey, Rc<BezPath>)>,
    /// The connection to the selected object in the path last handed out
    /// for editing, if it's there.
    pub(crate) route: Option<RouteSlot>,
    /// The line handed out is a straight one, shown for a fill that has
    /// just an angle, with a point at its middle that isn't the fill's
    /// yet: where that point is. Pulled aside it bends the line, and is
    /// kept; left where it is, it's no part of what's kept.
    pub(crate) middle: Option<P>,
    /// Points of the selected object's outline are picked with Direct
    /// Selection, which edits its direction line and its connection as
    /// well: those two are out of the way (not handed out, drawn or taken hold of)
    /// until the points are let go of.
    pub(crate) lines_away: bool,
}

/// An object's connection in the path being edited: the subpath it is
/// (the last), the object it leads to (its uid), and the way as it was
/// handed out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RouteSlot {
    pub at: usize,
    pub uid: usize,
    base: SubPath,
}

/// What of a connection is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OnRoute {
    /// A point it turns at: which of its path's anchors.
    Point(usize),
    /// A stretch between two.
    Stretch,
    /// The middle of a straight stretch (from which anchor): a point to
    /// pull out, a new turn of the thread.
    Middle(usize),
}

/// The middles of a connection's straight stretches, each with the anchor
/// its stretch starts at: where a point is pulled out to re-route it.
pub(crate) fn route_middles(sp: &SubPath) -> Vec<(usize, P)> {
    sp.segments()
        .into_iter()
        .filter(|&(a, b)| {
            let c = sp.cubic(a, b);
            c[1] == c[0] && c[2] == c[3] && c[0] != c[3]
        })
        .map(|(a, b)| (a, sp.anchors[a].p.lerp(sp.anchors[b].p, 0.5)))
        .collect()
}

/// A connection's middle point drawn at `c`: a ring in the connection's
/// colour, emptier than the points it turns at.
pub(crate) fn draw_route_middle(painter: &egui::Painter, c: Pos2) {
    let [r, g, b] = crate::tools::ROUTE_RGB;
    painter.circle_filled(c, 4.5, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
    painter.circle_filled(c, 3.5, Color32::from_rgb(r, g, b));
    painter.circle_filled(c, 2.0, Color32::from_rgb(20, 20, 20));
}

/// Whether a stretch from `a` to `b` on screen is long enough to show a
/// middle point between its ends without crowding them.
pub(crate) fn middle_has_room(a: Pos2, b: Pos2) -> bool {
    a.distance(b) >= 28.0
}

/// Where an object's direction line is in the path being edited.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum LineSlot {
    /// It has none, or it isn't shown with this tool.
    #[default]
    None,
    /// This subpath (the last).
    At(usize),
    /// It was there, and the edit took it away (too few points left).
    Gone,
}

/// What a path with its line was made from: the object, the document's
/// revision, whether it's the line alone, and the line as the object
/// keeps it (or, with none, the angle and the zoom a straight one is
/// shown for).
type LineKey = (usize, u64, bool, u64);

/// The colour a direction line is drawn in (the angle arrow's): yellow.
/// (Connections were yellow too, told from it only by being dashed:
/// they're green now, see `tools::ROUTE_RGB`.)
pub(crate) const LINE_COLOR: Color32 = Color32::from_rgb(255, 200, 60);

pub(crate) use zigzag::design::set_fill_line;

/// Said when an end of a connection is asked to go.
fn locked_end() -> String {
    tr("A connection's ends stay where the thread leaves one object and begins the next.").into()
}

/// An object's corners as their widgets show them.
struct Corners {
    uid: usize,
    rev: u64,
    /// None: no widgets for this one (text, or more points than is useful).
    live: Option<LiveCorners>,
    /// The corners of the uncut outline, each with the radius it's drawn at.
    corners: Vec<(bezier::Corner, f64)>,
    /// For each point of the path as drawn (per subpath), the anchor of
    /// the uncut outline it comes from: a rounded corner's two points come
    /// from that corner.
    from: Vec<Vec<usize>>,
}

/// How far a corner's widget keeps from the corner's two sides, on screen
/// (beyond the stitches of an outline sewn along them).
const WIDGET_CLEAR_PX: f64 = 15.0;
/// Corners with a side shorter than this on screen show no widget.
const WIDGET_SIDE_PX: f64 = 36.0;

/// A point, handle or segment drag in progress.
pub struct PointDrag {
    base_path: BezPath,
    index: usize,
    start: P,
    grab: Grab,
    /// The anchor grabbed (it snaps; the other selected ones follow it).
    lead: Option<AnchorRef>,
    /// The corner widget grabbed, the corners it rounds (anchors of the
    /// uncut outline), and the radius so far.
    corner: Option<bezier::Corner>,
    corners: Vec<AnchorRef>,
    pub radius: Option<f64>,
    /// A corner drag: the corners as it began (with the radius the grabbed
    /// one was drawn at) and as they are now, and whether the pointer has
    /// left the press (a press held still rounds nothing).
    live: Option<(LiveCorners, f64)>,
    now: Option<LiveCorners>,
    moved: bool,
    /// A corner drag shows its result in the document's shapes as it goes
    /// (the stitches follow); this is what to put back when it ends: the
    /// document revision it was shown in, and each shape's geometry by uid.
    shown: Option<(u64, Vec<(usize, Geometry)>)>,
    /// The path's points that stay put, which the dragged one snaps to:
    /// the same for the whole of a drag, so found at its first move.
    others: Option<Rc<[P]>>,
    pub path: BezPath,
}

#[derive(Clone, Copy, Debug)]
enum Grab {
    /// The selected anchors (with their handles).
    Anchors,
    /// One handle; `smooth`: the opposite one turns with it.
    Handle {
        at: AnchorRef,
        out: bool,
        smooth: bool,
    },
    /// A curved segment, grabbed at `t`: dragging bends it so the point
    /// grabbed follows the pointer (both handles move; smooth anchors stay
    /// smooth).
    Segment { s: usize, a: usize, t: f64 },
    /// A corner widget: dragging it into the corner rounds the corners in
    /// `PointDrag::corners` (Illustrator's Live Corners).
    Corner,
    /// The Anchor Point tool dragging from a point: a pair of smooth
    /// handles pulled out of it, the leading one under the pointer.
    Pull { at: AnchorRef },
}

/// Whether anchor `k` of `sp` is a point with no handles in a straight
/// stretch: its neighbours either side of it, in line with it (as a point
/// clicked onto a straight line is).
fn in_a_straight(sp: &SubPath, k: usize) -> bool {
    let (Some(a), Some(m), Some(b)) = (k.checked_sub(1).and_then(|j| sp.anchors.get(j)), sp.anchors.get(k), sp.anchors.get(k + 1))
    else {
        return false;
    };
    let (u, v) = (m.p - a.p, b.p - m.p);
    !m.has_handles()
        && a.h_out == a.p
        && b.h_in == b.p
        && u.dot(v) > 0.0
        && zigzag::geom::cross(u, v).abs() <= 1e-3 * u.len() * v.len()
}

/// What's under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// A corner's widget.
    Corner(AnchorRef),
    Handle(AnchorRef, bool),
    Anchor(AnchorRef),
    Segment(usize, usize, f64),
    Object(usize),
    Nothing,
}

const BLUE: Color32 = Color32::from_rgb(40, 140, 255);

/// Handles worth showing: those of the selected anchors, and the ones facing
/// them on neighbouring anchors. (anchor, out-handle?)
fn visible_handles(path: &BezPath, selected: &[AnchorRef]) -> Vec<(AnchorRef, bool)> {
    let mut v = Vec::new();
    for &(s, k) in selected {
        let Some(sp) = path.get(s) else { continue };
        let n = sp.anchors.len();
        if k >= n {
            continue;
        }
        v.push(((s, k), false));
        v.push(((s, k), true));
        if k > 0 || sp.closed {
            v.push(((s, (k + n - 1) % n), true));
        }
        if k + 1 < n || sp.closed {
            v.push(((s, (k + 1) % n), false));
        }
    }
    v.retain(|&((s, k), out)| {
        let a = path[s].anchors[k];
        (if out { a.h_out } else { a.h_in }) != a.p
    });
    v.dedup();
    v
}

/// Every anchor of a path (the Anchor Point tool shows all their handles).
fn all_anchors(path: &BezPath) -> Vec<AnchorRef> {
    path.iter()
        .enumerate()
        .flat_map(|(s, sp)| (0..sp.anchors.len()).map(move |k| (s, k)))
        .collect()
}

fn handle_pos(path: &BezPath, (s, k): AnchorRef, out: bool) -> P {
    let a = path[s].anchors[k];
    if out { a.h_out } else { a.h_in }
}

impl Studio {
    /// Whether the selected object can be edited point by point (without
    /// cloning its outline).
    pub fn has_editable_path(&mut self) -> bool {
        if self.path_edit.drag.is_some() {
            return true;
        }
        let Some(i) = self.sel_index() else {
            return false;
        };
        self.outline_of(i).is_some()
    }

    /// The selected object's outline, if it can be edited point by point.
    pub fn editable_path(&mut self) -> Option<Rc<BezPath>> {
        if let Some(d) = &self.path_edit.drag {
            return Some(Rc::new(d.path.clone()));
        }
        // (An object whose stitches are being edited: its needle points
        // are the path, with no line, connection or corners to it.)
        self.path_edit.lines_away = false;
        if let Some(path) = self.stitch_edit_path() {
            self.path_edit.line = LineSlot::None;
            self.path_edit.line_only = false;
            self.path_edit.route = None;
            self.path_edit.middle = None;
            self.path_edit.corners = None;
            return path;
        }
        let Some(i) = self.sel_index() else {
            self.path_edit.line = LineSlot::None;
            self.path_edit.route = None;
            self.path_edit.middle = None;
            return None;
        };
        let uid = self.doc.shapes[i].uid;
        if self.path_edit.points_of != Some(uid) {
            self.path_edit.selected.clear();
            self.path_edit.points_of = Some(uid);
        }
        let outline = self.outline_of(i);
        let path = self.with_line(i, outline.clone());
        if let Some(p) = &path {
            self.path_edit
                .selected
                .retain(|&(s, k)| p.get(s).is_some_and(|sp| k < sp.anchors.len()));
        }
        self.refresh_corners(i, outline.as_deref());
        path
    }

    /// Whether object `i` is sewn as a fill whose rows a line can lead.
    pub(crate) fn is_fill(&self, i: usize) -> bool {
        self.doc.shapes.get(i).is_some_and(|s| {
            s.params.kind.unwrap_or(Kind::Fill) == Kind::Fill
                && matches!(s.geometry, Geometry::Fill { .. })
        })
    }

    /// Whether the tool in hand edits a selected fill's direction line
    /// along with its outline.
    pub(crate) fn line_tools(&self) -> bool {
        matches!(
            self.tool,
            Tool::Direct | Tool::Pen | Tool::Curvature | Tool::AddAnchor | Tool::DeleteAnchor | Tool::Anchor
        )
    }

    /// The straight line the Fill Angle tool shows across fill `i` that
    /// has no line of its own: through its middle at its angle, as long
    /// as the angle's arrow. Three points: its ends, which turn it, and
    /// its middle, which bends it (see `PathEdit::middle`).
    fn straight_line(&self, i: usize) -> SubPath {
        let s = &self.doc.shapes[i];
        let b = crate::app::shape_bounds(s);
        let c = b.center();
        let scale = (self.view.scale as f64).max(1e-6);
        let half = (0.3 * b.width().hypot(b.height())).clamp(240.0 / scale, 1600.0 / scale);
        let a = s.params.fill_angle().to_radians();
        let d = P::new(a.cos(), a.sin()) * half;
        SubPath {
            anchors: vec![bezier::Anchor::corner(c - d), bezier::Anchor::corner(c), bezier::Anchor::corner(c + d)],
            closed: false,
        }
    }

    /// The way the thread is sewn to object `i` from the one before it, as
    /// a path: the route kept with it (as it's sewn: its ends are the
    /// plan's), or the connection the planner made, in as few points as go
    /// the same way. None where the thread is cut before it, or it's the
    /// first thing sewn.
    pub(crate) fn route_of(&self, i: usize) -> Option<SubPath> {
        let s = &self.doc.shapes[i];
        if let Some(via) = &s.params.via {
            let (from, to) = match self.design.routes.iter().find(|(si, _)| *si == i) {
                Some((_, way)) => (*way.first()?, *way.last()?),
                // (A plan a step behind the document hasn't the route of
                // a connection only just made the object's: between the
                // ends it was last shown with, until the plan has.)
                None if !self.plan_is_current() => {
                    let (_, from, to) = self.route_last.get().filter(|l| l.0 == s.uid)?;
                    (from, to)
                }
                None => return None,
            };
            self.route_last.set(Some((s.uid, from, to)));
            return Some(zigzag::design::route_path(from, via, to));
        }
        if !self.plan_is_current() {
            return None;
        }
        let ways = self.connections();
        let c = ways.iter().find(|c| c.uid == s.uid && !c.kept)?;
        let way = crate::tools::simplified(&c.way, 1.5);
        if let (Some(&from), Some(&to)) = (way.first(), way.last()) {
            self.route_last.set(Some((s.uid, from, to)));
        }
        (way.len() >= 2).then(|| SubPath {
            anchors: way.iter().map(|&q| bezier::Anchor::corner(q)).collect(),
            closed: false,
        })
    }

    /// Whether `q` is on a point, a handle or a segment of `path`, the
    /// one being edited.
    pub(crate) fn on_path(&self, path: Option<&BezPath>, q: P, tol: f64) -> bool {
        path.is_some()
            && matches!(
                self.direct_hit(path, q, tol),
                Hit::Anchor(_) | Hit::Handle(..) | Hit::Corner(_) | Hit::Segment(..)
            )
    }

    /// What of the one selected object's connection is at `q`, where the
    /// Selection tool shows it (a route kept with the object, or the
    /// planner's connection once it's been clicked): one of the points it
    /// turns at (which, among its path's), or a stretch of it. Not its
    /// two ends, which aren't its to move.
    /// The stretch of connection `sp` whose middle point is at `q`: one
    /// that's drawn (see [`middle_has_room`]), not one too short to show.
    fn route_middle_at(&self, sp: &SubPath, q: P, tol: f64) -> Option<usize> {
        let to = |p: P| self.view.to_screen(self.canvas_rect, p);
        route_middles(sp)
            .into_iter()
            .find(|&(a, m)| {
                let b = (a + 1) % sp.anchors.len();
                m.dist(q) <= tol && middle_has_room(to(sp.anchors[a].p), to(sp.anchors[b].p))
            })
            .map(|(a, _)| a)
    }

    pub(crate) fn on_connection(&self, q: P, tol: f64) -> Option<OnRoute> {
        if !self.prefs.edit_connections || self.shows_shapes() {
            return None;
        }
        let [i] = self.sel_indices()[..] else { return None };
        let s = &self.doc.shapes[i];
        if s.params.via.is_none() && self.route_taken != Some(s.uid) {
            return None;
        }
        let path = vec![self.route_of(i)?];
        let last = path[0].anchors.len().saturating_sub(1);
        if let Some((_, k)) = bezier::hit_anchor(&path, q, tol) {
            return (k > 0 && k < last).then_some(OnRoute::Point(k));
        }
        if let Some(a) = self.route_middle_at(&path[0], q, tol) {
            return Some(OnRoute::Middle(a));
        }
        bezier::hit_segment(&path, q, tol).map(|_| OnRoute::Stretch)
    }

    /// A press at `q` on the selected object's connection, with Direct
    /// Selection in hand (the Selection tool takes it up for as long as
    /// the drag lasts): a point of it is moved, a straight stretch has a
    /// point pulled out of it, a curved one bends. True when it took the
    /// press.
    pub(crate) fn press_connection(&mut self, q: P, tol: f64, mods: DragMods) -> bool {
        let Some(path) = self.editable_path() else { return false };
        let Some(n) = self.path_edit.route.as_ref().map(|r| r.at) else { return false };
        let Some(sub) = path.get(n) else { return false };
        let alone = vec![sub.clone()];
        if let Some((_, k)) = bezier::hit_anchor(&alone, q, tol) {
            if self.locked(&path, (n, k)) {
                return false;
            }
            self.path_edit.selected = vec![(n, k)];
            self.begin_point_drag((*path).clone(), q, Grab::Anchors, Some((n, k)));
            return true;
        }
        // (A stretch's middle point: one pulled out right there.)
        if let Some(a) = self.route_middle_at(sub, q, tol) {
            let mods = DragMods { alt: false, ..mods };
            self.press_segment((*path).clone(), (n, a, 0.5), q, mods);
            return self.path_edit.drag.is_some();
        }
        if let Some((_, a, t)) = bezier::hit_segment(&alone, q, tol) {
            self.press_segment((*path).clone(), (n, a, t), q, mods);
            return self.path_edit.drag.is_some();
        }
        false
    }

    /// The object whose connection is in the path being edited (its uid).
    pub(crate) fn edited_route(&mut self) -> Option<usize> {
        if !self.line_tools() {
            return None;
        }
        self.editable_path();
        self.path_edit.route.as_ref().map(|r| r.uid)
    }

    /// Object `i`'s path as the tool in hand edits it: its outline, after
    /// it the direction line of a fill that has one, and last the
    /// connection the thread is sewn to it by; for the Fill Angle tool,
    /// the line alone (a straight one, where the fill has just an angle).
    /// Says where the line and the connection are in `PathEdit::line` and
    /// `PathEdit::route`.
    fn with_line(&mut self, i: usize, outline: Option<Rc<BezPath>>) -> Option<Rc<BezPath>> {
        let alone = self.tool == Tool::Angle;
        self.path_edit.line_only = alone;
        self.path_edit.line = LineSlot::None;
        self.path_edit.route = None;
        self.path_edit.middle = None;
        // (The outline's own points picked with Direct Selection: it's the
        // outline being edited, and the line and the connection that
        // cross it would only be caught by mistake. They're back when the
        // points are let go of: a click on the object, or off it. The
        // other path tools pick no points to let go of, and keep all
        // three in reach.)
        let own = outline.as_ref().map_or(0, |p| p.len());
        let picked = &self.path_edit.selected;
        self.path_edit.lines_away =
            self.tool == Tool::Direct && !picked.is_empty() && picked.iter().all(|&(s, _)| s < own);
        let tools = self.line_tools() && !self.path_edit.lines_away;
        // (And neither is there to take hold of with View › Editable
        // Stitch Direction or View › Editable Connections off, but the
        // line for the tool that's for it: they're drawn, see
        // `angle_indicator` and `show_routes`, and that's all.)
        // (Nor in the Shapes view, which is the shapes alone: neither is
        // drawn there.)
        let stitches = !self.shows_shapes();
        let (edit_line, edit_route) =
            (self.prefs.edit_direction && stitches, self.prefs.edit_connections && stitches);
        let s = &self.doc.shapes[i];
        let has = s.params.guide.as_ref().is_some_and(|g| g.len() >= 2);
        // (With a path tool, a fill that has just an angle has its straight
        // line to take hold of too, where the arrow is drawn: by its ends
        // and its middle, see `direct_hit`.)
        let straight = matches!(self.tool, Tool::Direct | Tool::Anchor);
        let lined =
            self.is_fill(i) && (alone || ((has || straight) && tools && edit_line && outline.is_some()));
        if lined && !has {
            self.path_edit.middle = Some(crate::app::shape_bounds(s).center());
        }
        let route = if tools && edit_route { self.route_of(i) } else { None };
        if !lined && route.is_none() {
            return if alone { None } else { outline };
        }
        // (What the line and the connection are made from, in a number:
        // their points, or the angle and the zoom of a straight line.)
        let mut made: u64 = 0xcbf29ce484222325;
        let mut mix = |v: f64| made = (made ^ v.to_bits()).wrapping_mul(0x100000001b3);
        match &s.params.guide {
            _ if !lined => mix(0.5),
            Some(g) if has => {
                for q in g {
                    for v in [q.x, q.y, q.h_in.0, q.h_in.1, q.h_out.0, q.h_out.1] {
                        mix(v);
                    }
                }
                mix(s.origin.x);
                mix(s.origin.y);
            }
            _ => {
                mix(s.params.fill_angle());
                mix(self.view.scale as f64);
                let b = crate::app::shape_bounds(s);
                for v in [b.min.x, b.min.y, b.max.x, b.max.y] {
                    mix(v);
                }
            }
        }
        for a in route.iter().flat_map(|r| &r.anchors) {
            for v in [a.p.x, a.p.y, a.h_in.x, a.h_in.y, a.h_out.x, a.h_out.y] {
                mix(v);
            }
        }
        let key: LineKey = (s.uid, self.doc.rev(), alone, made);
        // (With no outline to edit, as text has none: the connection alone.)
        let own = if alone { None } else { outline };
        self.path_edit.line_only = own.is_none();
        let mut at = own.as_ref().map_or(0, |p| p.len());
        if lined {
            self.path_edit.line = LineSlot::At(at);
            at += 1;
        }
        if let Some(r) = &route {
            self.path_edit.route = Some(RouteSlot { at, uid: s.uid, base: r.clone() });
        }
        if let Some((k, p)) = &self.path_edit.with_line
            && *k == key
        {
            return Some(p.clone());
        }
        let mut path = own.map_or(Vec::new(), |p| (*p).clone());
        if lined {
            path.push(zigzag::design::fill_line_path(s).unwrap_or_else(|| self.straight_line(i)));
        }
        path.extend(route);
        let path = Rc::new(path);
        self.path_edit.with_line = Some((key, path.clone()));
        Some(path)
    }

    /// Whether `(s, k)` is one of the two ends of the connection in the
    /// path being edited: they're where the thread leaves one object and
    /// begins the next, not the path's to move or take out.
    fn locked(&self, path: &BezPath, (s, k): AnchorRef) -> bool {
        self.path_edit.route.as_ref().is_some_and(|r| {
            r.at == s && path.get(s).is_some_and(|sp| k == 0 || k + 1 == sp.anchors.len())
        })
    }

    /// Add a point to the path being edited, on its segment from anchor
    /// `a` of subpath `s`, at `t` along it (as `bezier::split`). On a
    /// straight stretch of a connection, a corner: the thread turns there.
    pub(crate) fn add_point(&self, path: &mut BezPath, s: usize, a: usize, t: f64) -> AnchorRef {
        let b = (a + 1) % path[s].anchors.len();
        let c = path[s].cubic(a, b);
        let straight = c[1] == c[0] && c[2] == c[3];
        let r = bezier::split(path, s, a, t);
        if straight && self.path_edit.route.as_ref().is_some_and(|x| x.at == s) {
            let n = path[s].anchors.len();
            for (k, both, out) in [(r.1, true, true), (a, false, true), ((r.1 + 1) % n, false, false)] {
                let q = &mut path[s].anchors[k];
                if both || out {
                    q.h_out = q.p;
                }
                if both || !out {
                    q.h_in = q.p;
                }
            }
        }
        r
    }

    /// Take points out of the path being edited (as `bezier::delete`,
    /// which drops a subpath left with too few), keeping track of where
    /// its direction line and its connection end up: a line left with one
    /// point is gone; a connection keeps its two ends.
    fn delete_points(&mut self, path: &mut BezPath, which: &[AnchorRef]) {
        // The connection (the last subpath) out of the way first.
        let mut route = None;
        if let Some(n) = self.path_edit.route.as_ref().map(|r| r.at)
            && n < path.len()
        {
            let of_route: Vec<AnchorRef> = which
                .iter()
                .filter(|&&r| r.0 == n && !self.locked(path, r))
                .map(|&(_, k)| (0, k))
                .collect();
            let mut sub = vec![path.remove(n)];
            bezier::delete(&mut sub, &of_route);
            route = sub.pop().map(|sp| (n, sp));
        }
        let which: Vec<AnchorRef> = match &route {
            Some((n, _)) => which.iter().copied().filter(|r| r.0 != *n).collect(),
            None => which.to_vec(),
        };
        match self.path_edit.line {
            LineSlot::At(n) if n < path.len() => {
                let mut line = vec![path.remove(n)];
                let of_line: Vec<AnchorRef> =
                    which.iter().filter(|r| r.0 == n).map(|&(_, k)| (0, k)).collect();
                let rest: Vec<AnchorRef> = which.iter().copied().filter(|r| r.0 != n).collect();
                bezier::delete(path, &rest);
                // (The line through the points left, as the Curvature
                // tool takes one out: two left are a straight line, an
                // angle, however they curved into the one between.)
                let mut ks: Vec<usize> = of_line.iter().map(|r| r.1).collect();
                ks.sort_unstable_by(|a, b| b.cmp(a));
                ks.dedup();
                if line[0].anchors.len() >= ks.len() + 2 {
                    for k in ks {
                        bezier::curvature_remove(&mut line[0], k);
                    }
                } else {
                    bezier::delete(&mut line, &of_line);
                }
                self.path_edit.line = match line.pop() {
                    Some(l) => {
                        path.push(l);
                        LineSlot::At(path.len() - 1)
                    }
                    None => LineSlot::Gone,
                };
            }
            _ => bezier::delete(path, &which),
        }
        if let Some((_, sp)) = route {
            path.push(sp);
            if let Some(r) = &mut self.path_edit.route {
                r.at = path.len() - 1;
            }
        }
    }

    /// Read object `i`'s corners for their widgets, if the document has
    /// changed since they were read. `path`: its outline as drawn.
    fn refresh_corners(&mut self, i: usize, path: Option<&BezPath>) {
        let (uid, rev) = (self.doc.shapes[i].uid, self.doc.rev());
        if self
            .path_edit
            .corners
            .as_ref()
            .is_some_and(|c| c.uid == uid && c.rev == rev)
        {
            return;
        }
        // The Selection tool's picked corners are of the outline as it
        // was: a change that wasn't a rounding of them lets go of them.
        if self.tool == Tool::Select && self.path_edit.picks_at != rev {
            self.path_edit.selected.clear();
        }
        // A traced outline's thousands of points get no corner widgets
        // (nor the work of finding its corners).
        let few = path.is_some_and(|p| p.iter().map(|sp| sp.anchors.len()).sum::<usize>() <= 200);
        // (Text's corners are its letters': no live ones, but Direct
        // Selection rounds them as it edits any of its points.)
        let live = match path {
            Some(p) if few => self
                .doc
                .live_corners(i)
                .ok()
                .or_else(|| Some(LiveCorners::plain(p.clone()))),
            _ => None,
        };
        let mut corners = Vec::new();
        let mut from = Vec::new();
        if let (Some(live), Some(path)) = (&live, path) {
            let fitted = bezier::fitted_radii(&live.base, |r| live.radius(r));
            corners = bezier::path_corners(&live.base)
                .into_iter()
                .map(|c| {
                    let r = fitted
                        .iter()
                        .find(|(at, _)| *at == c.at_ref)
                        .map_or(0.0, |(_, r)| *r);
                    (c, r)
                })
                .collect();
            // Which corner each drawn point is of, by where it is (a path
            // read back from the file may have dropped a doubled point).
            let (cut, of) = live.path_from();
            from = path
                .iter()
                .enumerate()
                .map(|(s, sp)| {
                    sp.anchors
                        .iter()
                        .map(|a| {
                            cut.get(s)
                                .and_then(|c| {
                                    (0..c.anchors.len())
                                        .map(|k| (k, c.anchors[k].p.dist(a.p)))
                                        .min_by(|x, y| x.1.total_cmp(&y.1))
                                })
                                .filter(|(_, d)| *d < 0.05)
                                .map_or(usize::MAX, |(k, _)| of[s][k])
                        })
                        .collect()
                })
                .collect();
        }
        self.path_edit.corners = Some(Corners {
            uid,
            rev,
            live,
            corners,
            from,
        });
    }

    /// The selected object's corners, as last read (see `editable_path`),
    /// if they're still those of the document as it is.
    fn corners_now(&self) -> Option<&Corners> {
        let uid = self.doc.shapes.get(self.sel_index()?)?.uid;
        self.path_edit
            .corners
            .as_ref()
            .filter(|c| c.uid == uid && c.rev == self.doc.rev() && c.live.is_some())
    }

    /// The corners (anchors of the uncut outline) that drawn points belong to.
    fn corners_of_points(c: &Corners, points: &[AnchorRef]) -> Vec<AnchorRef> {
        points
            .iter()
            .filter_map(|&(s, a)| Some((s, *c.from.get(s)?.get(a)?)))
            .filter(|(_, k)| *k != usize::MAX)
            .collect()
    }

    /// The drawn points of the corner at `at` (of the uncut outline).
    fn points_of_corner(c: &Corners, (s, k): AnchorRef) -> Vec<AnchorRef> {
        c.from.get(s).map_or(Vec::new(), |from| {
            (0..from.len())
                .filter(|a| from[*a] == k)
                .map(|a| (s, a))
                .collect()
        })
    }

    /// How far the stitches of an outline reach inside the selected
    /// object's path: half the width its stroke is sewn at.
    fn outline_reach(&self) -> f64 {
        let Some(id) = self.sel_index().map(|i| &self.doc.shapes[i].id) else {
            return 0.0;
        };
        self.sel_indices()
            .into_iter()
            .map(|i| &self.doc.shapes[i])
            .chain(
                self.doc
                    .shapes
                    .iter()
                    .filter(|s| !id.is_empty() && s.id == *id),
            )
            .filter(|s| s.params.kind != Some(zigzag::params::Kind::Skip) && !s.params.hidden())
            .filter_map(|s| match &s.geometry {
                Geometry::Stroke { width, .. } => Some(width / 2.0),
                Geometry::Fill { .. } => None,
            })
            .fold(0.0, f64::max)
    }

    /// Object `i`'s outline as editable points (cached until the document
    /// changes).
    pub fn outline_of(&mut self, i: usize) -> Option<Rc<BezPath>> {
        let uid = self.doc.shapes.get(i)?.uid;
        let rev = self.doc.rev();
        if let Some((r, p)) = self.path_edit.outlines.get(&uid)
            && *r == rev
        {
            return p.clone();
        }
        let path = self.doc.edit_path(i).ok().map(Rc::new);
        // Outlines of an older document go.
        self.path_edit.outlines.retain(|_, (r, _)| *r == rev);
        self.path_edit.outlines.insert(uid, (rev, path.clone()));
        path
    }

    /// Whether the Selection tool shows corner widgets: on one selected
    /// shape (its outline, selected with it, is the same path) that can be
    /// edited (neither it nor the other half of its element is locked),
    /// and not on text, which is its letters.
    pub fn select_corners(&self) -> bool {
        self.tool == Tool::Select
            && !self.playing
            && self.layout.distort_dialog.is_none()
            && self.subjects().len() == 1
            && self.sel_index().is_some_and(|i| {
                let id = &self.doc.shapes[i].id;
                self.free(i)
                    && self.doc.lettering(i).is_none()
                    && self
                        .doc
                        .shapes
                        .iter()
                        .all(|s| id.is_empty() || s.id != *id || !s.params.locked())
            })
    }

    /// The corner widgets of the selected object (as `editable_path` last
    /// read it): each corner worth one (sides long enough on screen) and
    /// where its circle sits: inside the corner, clear of its sides and of
    /// an outline's stitches; at the centre of its round, once that's
    /// further in. A rounded corner keeps its widget (its corner being the
    /// one of the outline before it was rounded). Direct Selection shows
    /// the selected points' corners when there are any (those round
    /// together); the Selection tool shows every corner of the one shape
    /// selected, the picked ones filled in.
    pub fn corner_widgets(&self) -> Vec<(bezier::Corner, P)> {
        let direct = match self.tool {
            Tool::Direct => true,
            Tool::Select if self.select_corners() => false,
            _ => return Vec::new(),
        };
        let Some(c) = self.corners_now() else {
            return Vec::new();
        };
        if c.corners.len() > 64 {
            return Vec::new();
        }
        let shown = (direct && !self.path_edit.selected.is_empty())
            .then(|| Self::corners_of_points(c, &self.path_edit.selected));
        let px = 10.0 / self.view.scale as f64;
        let clear = WIDGET_CLEAR_PX * px + self.outline_reach();
        c.corners
            .iter()
            .filter(|(c, _)| shown.as_ref().is_none_or(|s| s.contains(&c.at_ref)))
            .filter(|(c, _)| c.lu.min(c.lv) > WIDGET_SIDE_PX * px)
            .filter_map(|&(c, r)| {
                // Along the bisector: half the angle between the sides
                // has this cosine and sine.
                let b = c.u + c.v;
                let cos = b.len() / 2.0;
                let sin = (1.0 - cos * cos).max(0.0).sqrt();
                if cos <= 1e-9 || sin <= 1e-9 {
                    return None;
                }
                // Clear of both sides, no further than level with half
                // the shorter one; or the centre of the round.
                let inset = (clear / sin).min(c.lu.min(c.lv) / (2.0 * cos));
                Some((c, c.at + b * ((r / sin).max(inset) / b.len())))
            })
            .collect()
    }

    /// The corner whose widget is under `q` (design units), if one is.
    fn corner_at(&self, q: P) -> Option<AnchorRef> {
        let reach = 6.0 * 10.0 / self.view.scale as f64;
        self.corner_widgets()
            .into_iter()
            .filter(|(_, w)| w.dist(q) <= reach)
            .min_by(|a, b| a.1.dist(q).total_cmp(&b.1.dist(q)))
            .map(|(c, _)| c.at_ref)
    }

    /// The handles drawn and grabbable: the selected points' (and their
    /// neighbours'); with the Anchor Point tool, every one.
    fn shown_handles(&self, path: &BezPath) -> Vec<(AnchorRef, bool)> {
        // (The Fill Angle tool's line is a few points: all their handles.)
        if matches!(self.tool, Tool::Anchor | Tool::Angle) || self.path_edit.show_all {
            visible_handles(path, &all_anchors(path))
        } else {
            visible_handles(path, &self.path_edit.selected)
        }
    }

    /// Whether one of `path`'s points is under `q`: a corner widget, a
    /// handle's end or an anchor. It is what [`Studio::direct_hit`] finds
    /// before it looks along the segments and through the document's
    /// objects, which a pointer only passing over needn't wait for.
    fn over_point(&self, path: Option<&BezPath>, q: P, tol: f64) -> bool {
        let Some(path) = path else {
            return false;
        };
        self.corner_at(q).is_some()
            || self
                .shown_handles(path)
                .into_iter()
                .any(|(a, out)| (handle_pos(path, a, out) - q).len() <= tol)
            || bezier::hit_anchor(path, q, tol).is_some()
    }

    fn direct_hit(&self, path: Option<&BezPath>, q: P, tol: f64) -> Hit {
        if let Some(path) = path {
            if let Some(at) = self.corner_at(q) {
                return Hit::Corner(at);
            }
            for (a, out) in self.shown_handles(path) {
                if (handle_pos(path, a, out) - q).len() <= tol {
                    return Hit::Handle(a, out);
                }
            }
            if let Some(a) = bezier::hit_anchor(path, q, tol) {
                return Hit::Anchor(a);
            }
            // (The middle of a connection's straight stretch: a point
            // pulled out of it there.)
            if let Some(n) = self.path_edit.route.as_ref().map(|r| r.at)
                && let Some(sp) = path.get(n)
                && let Some(a) = self.route_middle_at(sp, q, tol)
            {
                return Hit::Segment(n, a, 0.5);
            }
            if let Some((s, a, t)) = bezier::hit_segment(path, q, tol)
                // (The straight line of a fill that has just an angle is
                // held by its points alone: between them, the fill is
                // the fill, to pick up and move as ever.)
                && !(self.path_edit.middle.is_some()
                    && !self.path_edit.line_only
                    && self.path_edit.line == LineSlot::At(s))
            {
                return Hit::Segment(s, a, t);
            }
        }
        // (While an object's stitches are edited, nothing else is there
        // to pick up, nor is the object itself to drag about.)
        if self.stitch_edit_index().is_some() {
            return Hit::Nothing;
        }
        // (An outline's points are its shape's: over it, the shape.)
        match crate::canvas::hit_test(&self.doc.shapes, q, tol) {
            Some(i) => Hit::Object(self.shape_of(i)),
            None => Hit::Nothing,
        }
    }

    /// Commit a new outline for the selected object as one undo step:
    /// `path` as `editable_path` handed it out and an edit left it. A
    /// fill's direction line among its subpaths is kept with the fill (and
    /// with the others selected that are sewn as it is), not in the
    /// outline.
    pub(crate) fn commit_path(&mut self, path: BezPath, what: &str) {
        // (Needle points being edited are kept as the object's stitches,
        // not as its outline.)
        let Some(mut path) = self.keep_stitch_edit(path, what) else {
            return;
        };
        let Some(i) = self.sel_index() else { return };
        // (The connection is the last of its subpaths. It's the object's
        // to keep only when the edit changed the way it goes: its ends
        // are the plan's.)
        let mut route = None;
        if let Some(r) = &self.path_edit.route
            && r.at < path.len()
        {
            let via = zigzag::design::route_from(&path.remove(r.at));
            if via != zigzag::design::route_from(&r.base) {
                route = Some((r.uid, via));
            }
        }
        let line: Option<Option<SubPath>> = match self.path_edit.line {
            LineSlot::None => None,
            LineSlot::At(n) if n < path.len() => {
                let mut line = path.remove(n);
                // A straight line's middle point that wasn't pulled aside
                // (it has no handles, and is where it was, or between two
                // ends alone) was only shown: it isn't kept.
                let last = line.anchors.len().saturating_sub(1);
                if let Some(c) = self.path_edit.middle
                    && let Some(m) = (1..last).find(|&k| {
                        let a = &line.anchors[k];
                        !a.has_handles() && (last == 2 || a.p.dist(c) < 1e-6)
                    })
                {
                    line.anchors.remove(m);
                    self.path_edit.selected.retain(|&(s, k)| s != n || k != m);
                    for r in self.path_edit.selected.iter_mut().filter(|r| r.0 == n && r.1 > m) {
                        r.1 -= 1;
                    }
                }
                Some(Some(line))
            }
            LineSlot::At(_) | LineSlot::Gone => Some(None),
        };
        let outline_too = !self.path_edit.line_only;
        if outline_too && path.is_empty() {
            self.delete_selection();
            self.path_edit.selected.clear();
            return;
        }
        // (An edit of the line alone leaves the outline as it's written.)
        let outline = (outline_too && self.outline_of(i).as_deref() != Some(&path)).then_some(path);
        let mut lined = Vec::new();
        if line.is_some() {
            lined.push(self.doc.shapes[i].uid);
            lined.extend(
                self.sewn_alike(i)
                    .into_iter()
                    .filter(|&j| self.is_fill(j))
                    .map(|j| self.doc.shapes[j].uid),
            );
        }
        let routed = route.is_some();
        // (Nothing of it changed, as when a straight line's middle point,
        // which was only shown, is taken out: no step to undo.)
        let same_line = line.as_ref().is_none_or(|line| {
            self.doc.shapes.iter().filter(|s| lined.contains(&s.uid)).all(|s| {
                let mut as_set = s.clone();
                set_fill_line(&mut as_set, line.as_ref());
                as_set.params.guide == s.params.guide
                    && as_set.params.fill_angle() == s.params.fill_angle()
            })
        });
        if outline.is_none() && !routed && same_line {
            return;
        }
        let done = self.structural(|d| {
            if let Some(p) = &outline {
                d.set_path(i, p)?;
            }
            if let Some(line) = &line {
                for s in d.shapes.iter_mut().filter(|s| lined.contains(&s.uid)) {
                    set_fill_line(s, line.as_ref());
                }
            }
            if let Some((uid, via)) = route
                && let Some(s) = d.shapes.iter_mut().find(|s| s.uid == uid)
            {
                s.params.via = Some(via);
            }
            Ok(())
        });
        match done {
            Ok(()) => {
                self.status = what.into();
                if routed {
                    self.names = self.doc.object_names();
                }
            }
            Err(e) => self.status = tr!("Couldn't edit the path: {error}", error = format!("{e:#}")),
        }
    }

    fn begin_point_drag(&mut self, path: BezPath, start: P, grab: Grab, lead: Option<AnchorRef>) {
        // (One left hanging, its release missed, isn't carried into this.)
        self.cancel_point_drag();
        let Some(index) = self.sel_index() else {
            return;
        };
        self.snap_targets(Some(self.doc.shapes[index].uid), false);
        self.path_edit.drag = Some(PointDrag {
            base_path: path.clone(),
            index,
            start,
            grab,
            lead,
            corner: None,
            corners: Vec::new(),
            radius: None,
            live: None,
            now: None,
            moved: false,
            shown: None,
            others: None,
            path,
        });
    }

    /// Start rounding from the widget of the corner at `at` (Illustrator's
    /// Live Corners, as VectorCraft has them): the corners it rounds all
    /// take the radius the pointer gives this one, more or less than they
    /// had. Direct Selection rounds the corners whose widgets show: the
    /// selected points', or all of them. The Selection tool rounds every
    /// corner of the shape, unless some were picked by clicking their
    /// widgets: then just those, or just this one when it isn't among them.
    fn begin_corner_drag(&mut self, path: Rc<BezPath>, at: AnchorRef, q: P) {
        let widgets = self.corner_widgets();
        let Some(c) = widgets
            .iter()
            .find(|(c, _)| c.at_ref == at)
            .map(|(c, _)| *c)
        else {
            return;
        };
        let Some(now) = self.corners_now() else {
            return;
        };
        let Some(live) = now.live.clone() else {
            return;
        };
        let drawn = now
            .corners
            .iter()
            .find(|(c, _)| c.at_ref == at)
            .map_or(0.0, |(_, r)| *r);
        let every: Vec<AnchorRef> = now.corners.iter().map(|(c, _)| c.at_ref).collect();
        let set: Vec<AnchorRef> = if self.tool == Tool::Select {
            let picked = &mut self.path_edit.selected;
            if picked.is_empty() {
                every
            } else {
                if !picked.contains(&at) {
                    *picked = vec![at];
                    self.path_edit.picks_at = self.doc.rev();
                }
                self.path_edit.selected.clone()
            }
        } else {
            widgets.iter().map(|(c, _)| c.at_ref).collect()
        };
        self.begin_point_drag((*path).clone(), q, Grab::Corner, None);
        if let Some(d) = &mut self.path_edit.drag {
            d.corner = Some(c);
            d.corners = set;
            d.live = Some((live, drawn));
        }
    }

    fn update_point_drag(&mut self, q: P, mods: DragMods) {
        let selected = self.path_edit.selected.clone();
        let Some(d) = &mut self.path_edit.drag else {
            return;
        };
        let uid = self.doc.shapes.get(d.index).map(|s| s.uid);
        let (start, base_path, grab, lead) = (d.start, d.base_path.clone(), d.grab, d.lead);
        // The rest of this path's points are targets too.
        // Not the points being dragged, nor a handle's own anchor (it
        // would snap onto it and vanish). (Neither the path nor what's
        // dragged changes under a drag: they're gathered once.)
        let others = d
            .others
            .get_or_insert_with(|| {
                let skip: Vec<AnchorRef> = match grab {
                    Grab::Anchors => selected.clone(),
                    Grab::Handle { at, .. } | Grab::Pull { at } => vec![at],
                    _ => vec![],
                };
                Studio::anchors_except(&base_path, &skip).into()
            })
            .clone();
        self.snap_targets(uid, true);
        let mut delta = q - start;
        // The grabbed point snaps (Shift: keeps to 45° from where it was,
        // sliding into line with a target); the others move with it.
        match grab {
            Grab::Anchors => {
                if let Some((s, k)) = lead
                    && let Some(a) = base_path.get(s).and_then(|sp| sp.anchors.get(k))
                {
                    let from = mods.shift.then_some(a.p);
                    delta = self.snap_point(a.p + delta, from, mods.shift, &others) - a.p;
                } else if mods.shift && delta.len() > 0.0 {
                    delta = bezier::constrain_45(P::default(), delta);
                }
            }
            Grab::Handle {
                at: (s, k), out, ..
            } => {
                let a = base_path[s].anchors[k];
                let h = if out { a.h_out } else { a.h_in };
                // Level and upright from its anchor, other points.
                delta = self.snap_point(h + delta, Some(a.p), mods.shift, &others) - h;
            }
            Grab::Pull { at: (s, k) } => {
                // The leading handle under the pointer, level and upright
                // from its point too.
                let a = base_path[s].anchors[k];
                delta = self.snap_point(a.p + delta, Some(a.p), mods.shift, &others) - a.p;
            }
            Grab::Segment { .. } | Grab::Corner => {}
        }
        let px = 10.0 / self.view.scale as f64;
        // (A connection's two ends stay where they are, whatever is
        // dragged, and take no handles.)
        let ends = self.path_edit.route.as_ref().and_then(|r| {
            let sp = base_path.get(r.at)?;
            Some((r.at, *sp.anchors.first()?, *sp.anchors.last()?))
        });
        // (A straight line's middle point, while it isn't the fill's yet.)
        let middle = match (self.path_edit.middle, self.path_edit.line) {
            (Some(_), LineSlot::At(n)) => Some(n),
            _ => None,
        };
        // With the Fill Angle tool, a smooth point of the fill's line on
        // its own (or a point in a straight stretch of it) bends the line
        // through it, as the Curvature tool drags a point: only the two
        // stretches at it change, and an end next to it that curves still
        // curves into them. A corner, like a Peak's point, just moves.
        let bend = match (self.tool, grab, lead, self.path_edit.line) {
            (Tool::Angle, Grab::Anchors, Some((s, k)), LineSlot::At(n))
                if s == n && middle.is_none() && selected == [(s, k)] =>
            {
                base_path
                    .get(s)
                    .filter(|sp| !bezier::open_end(sp, k) && (bezier::curvature_is_smooth(sp, k) || in_a_straight(sp, k)))
                    .map(|_| (s, k))
            }
            _ => None,
        };
        let Some(d) = &mut self.path_edit.drag else {
            return;
        };
        let mut path = base_path;
        match d.grab {
            Grab::Pull { at: (s, k) } => {
                let a = &mut path[s].anchors[k];
                if delta.len() > 1e-9 {
                    a.h_out = a.p + delta;
                    a.h_in = a.p - delta;
                }
            }
            Grab::Corner => {
                let (Some(c), Some((live, drawn))) = (d.corner, &d.live) else {
                    return;
                };
                // Until the pointer has left the press, nothing: a widget
                // pressed and held, or nudged a hair, rounds no corner.
                if !d.moved && delta.len() < 3.0 * px {
                    return;
                }
                d.moved = true;
                // From the radius it's drawn at, by how far the pointer has
                // gone along the corner's bisector; no more than fits.
                let set = |live: &LiveCorners, r: f64| {
                    let mut now = live.clone();
                    for &k in &d.corners {
                        now.set_radius(k, r);
                    }
                    now
                };
                let asked = (drawn + c.radius_change(delta)).max(0.0);
                let fits = set(live, asked).drawn(c.at_ref);
                let now = set(live, asked.min(fits));
                d.radius = Some(fits.min(asked));
                path = if now == *live { path } else { now.path() };
                d.now = Some(now);
            }
            Grab::Segment { s, a, t } => {
                bezier::bend_segment(&mut path[s], a, t, delta, !mods.alt);
            }
            Grab::Anchors if bend.is_some() => {
                let (s, k) = bend.unwrap_or_default();
                let sp = &mut path[s];
                let to = sp.anchors[k].p + delta;
                let last = sp.anchors.len() - 1;
                if last == 2 {
                    // (Three points: the arc of the circle through them,
                    // an end that was a corner one still.)
                    let ends = [sp.anchors[0].has_handles(), sp.anchors[2].has_handles()];
                    *sp = bezier::curvature_spline(
                        &[(sp.anchors[0].p, !ends[0]), (to, false), (sp.anchors[2].p, !ends[1])],
                        false,
                    );
                } else {
                    if !sp.anchors[k].has_handles() {
                        bezier::curvature_smooth(sp, k);
                    }
                    bezier::curvature_move(sp, k, to);
                    for end in [k - 1, k + 1] {
                        if (end == 0 || end == last) && sp.anchors[end].has_handles() {
                            bezier::curvature_smooth(sp, end);
                        }
                    }
                }
            }
            Grab::Anchors => {
                for &(s, k) in &selected {
                    if let Some(a) = path.get_mut(s).and_then(|sp| sp.anchors.get_mut(k)) {
                        a.p = a.p + delta;
                        a.h_in = a.h_in + delta;
                        a.h_out = a.h_out + delta;
                    }
                }
            }
            Grab::Handle {
                at: (s, k),
                out,
                smooth,
            } => {
                let a = &mut path[s].anchors[k];
                let target = (if out { a.h_out } else { a.h_in }) + delta;
                let other = if out { a.h_in } else { a.h_out };
                // Smooth points stay smooth unless Option breaks them.
                let other = if smooth && !mods.alt {
                    let v = target - a.p;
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
                    (a.h_out, a.h_in) = (target, other);
                } else {
                    (a.h_in, a.h_out) = (target, other);
                }
            }
        }
        // Only the outline follows the pointer: rewriting the SVG and
        // re-planning every stitch each frame made dragging crawl on big
        // designs. The document changes once, on release. (A corner being
        // rounded shows in the stitches too, without the SVG: see
        // `show_corner_drag`.)
        if let Some((at, first, last)) = ends
            && let Some(sp) = path.get_mut(at)
            && let [a, .., b] = &mut sp.anchors[..]
        {
            (*a, *b) = (first, last);
        }
        // A straight line's middle point: pulled aside, the line bends
        // through it as an arc of the circle through its ends and it
        // (each end curving into it, as the Curvature tool curves three
        // points); with an end pulled, it stays in the middle of a line
        // that's straight still.
        if let Some(n) = middle
            && matches!(d.grab, Grab::Anchors)
            && let Some(sp) = path.get_mut(n)
            && let [a, m, b] = &mut sp.anchors[..]
        {
            if selected.contains(&(n, 1)) {
                *sp = bezier::curvature_spline(&[(a.p, false), (m.p, false), (b.p, false)], false);
            } else {
                *m = bezier::Anchor::corner(a.p.lerp(b.p, 0.5));
            }
        }
        let same = d.path == path;
        d.path = path;
        if matches!(grab, Grab::Corner) && !same {
            self.show_corner_drag();
        }
    }

    /// A corner being rounded shows as it goes: the shapes of the path take
    /// the geometry the rounded outline will give them (the SVG isn't
    /// touched until the drag ends), and where planning fits in a frame
    /// the stitches are planned from that, here and now. (A bigger
    /// design's outline follows alone, its stitches when the drag ends:
    /// asked of the worker at every move, no plan would be the newest long
    /// enough to be shown.)
    fn show_corner_drag(&mut self) {
        let Some(d) = &mut self.path_edit.drag else {
            return;
        };
        // The document was read afresh under the drag (a save, an edit by
        // a shortcut): its shapes are no longer the ones this began with.
        if d.shown
            .as_ref()
            .is_some_and(|(rev, _)| *rev != self.doc.rev())
        {
            self.path_edit.drag = None;
            return;
        }
        let Some(shape) = self.doc.shapes.get(d.index) else {
            return;
        };
        if d.shown.is_none() {
            let id = shape.id.clone();
            let was = self
                .doc
                .shapes
                .iter()
                .enumerate()
                .filter(|(i, s)| *i == d.index || (!id.is_empty() && s.id == id))
                .map(|(_, s)| (s.uid, s.geometry.clone()))
                .collect();
            d.shown = Some((self.doc.rev(), was));
        }
        self.doc.preview_path(d.index, &d.path);
        if !self.planner.slow && !self.stitches_can_wait() {
            self.dirty = true;
            self.replan();
        }
    }

    /// Put back the shapes a corner drag showed its result in. (Not into
    /// a document that has changed since: its shapes were read afresh.)
    fn unshow_corner_drag(&mut self, shown: Option<(u64, Vec<(usize, Geometry)>)>) {
        let Some((rev, was)) = shown else { return };
        if self.doc.rev() != rev {
            return;
        }
        for (uid, geometry) in was {
            if let Some(s) = self.doc.shapes.iter_mut().find(|s| s.uid == uid) {
                s.geometry = geometry;
            }
        }
        self.dirty = true;
    }

    /// Drop the point drag in progress, nothing changed.
    pub(crate) fn cancel_point_drag(&mut self) {
        if let Some(d) = self.path_edit.drag.take() {
            self.unshow_corner_drag(d.shown);
        }
    }

    fn end_point_drag(&mut self) {
        let Some(d) = self.path_edit.drag.take() else {
            return;
        };
        // The undo step keeps the shapes as they were before the drag.
        self.unshow_corner_drag(d.shown);
        if matches!(d.grab, Grab::Corner) {
            if let (Some(now), Some((was, _))) = (d.now, d.live)
                && now != was
            {
                self.commit_corners(now, &d.corners);
            }
            // The stitches of what the drag left, before this frame draws
            // (they followed the drag; a frame of the old ones would flicker).
            self.plan_after_gesture();
            return;
        }
        if d.path != d.base_path {
            let what = match d.grab {
                Grab::Anchors => tr("Moved points."),
                Grab::Handle { .. } | Grab::Segment { .. } => tr("Reshaped the curve."),
                Grab::Corner => tr("Rounded the corners."),
                Grab::Pull { .. } => tr("Made a smooth point."),
            };
            self.commit_path(d.path, what);
        }
    }

    /// Round the selected object's corners as `live` says, as one undo
    /// step. They stay live: the uncut outline and the radii are kept with
    /// the path, so the same widgets round them more or less afterwards.
    /// `rounded`: the corners this changed, which stay picked (Selection
    /// tool) or selected (Direct Selection, as the points they are now).
    fn commit_corners(&mut self, live: LiveCorners, rounded: &[AnchorRef]) {
        let Some(i) = self.sel_index() else { return };
        let uid = self.doc.shapes[i].uid;
        let sharp = live.is_plain();
        match self.structural(|d| d.set_live_corners(i, &live)) {
            Ok(()) => {
                self.status = if sharp {
                    tr("Made the corners sharp.").into()
                } else {
                    tr("Rounded the corners.").into()
                }
            }
            Err(e) => {
                self.status = tr!("Couldn't round the corners: {error}", error = format!("{e:#}"));
                return;
            }
        }
        // (Writing the path may have moved the object in the list.)
        if self.sel_index().is_none() {
            self.restore_selection(&[uid]);
        }
        match self.tool {
            Tool::Select => self.path_edit.picks_at = self.doc.rev(),
            // The points picked are now the points of the same corners.
            _ if !self.path_edit.selected.is_empty() => {
                self.path_edit.selected.clear();
                self.editable_path();
                if let Some(c) = self.corners_now() {
                    self.path_edit.selected = rounded
                        .iter()
                        .flat_map(|&k| Self::points_of_corner(c, k))
                        .collect();
                }
            }
            _ => {}
        }
    }

    /// Corner widgets with the Selection tool: dragging one rounds every
    /// corner of the selected shape; a click on one picks that corner (it
    /// fills in), and a drag then rounds just the picked ones. Shift-click
    /// picks more; a click on the only one picked, or anywhere else, goes
    /// back to all of them. True when the pointer is a widget's this
    /// frame, and the Selection tool leaves it alone.
    pub fn corners_canvas(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        rect: Rect,
        mods: DragMods,
    ) -> bool {
        if self.tool != Tool::Select {
            return false;
        }
        if self.path_edit.drag.is_some() {
            if resp.dragged_by(egui::PointerButton::Primary)
                && let Some(pos) = resp.interact_pointer_pos()
            {
                self.update_point_drag(self.view.to_design(rect, pos), mods);
                ctx.request_repaint();
            }
            if resp.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()) {
                self.end_point_drag();
            }
            return true;
        }
        if self.drag.is_some() || self.marquee.is_some() {
            return false;
        }
        if !self.select_corners() {
            // (Picked corners are one shape's, while it's the one selected.)
            self.path_edit.selected.clear();
            return false;
        }
        let Some(path) = self.editable_path() else {
            return false;
        };
        let at = |s: &Studio, pos: Option<Pos2>| s.corner_at(s.view.to_design(rect, pos?));
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ctx
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos());
            let Some(c) = at(self, start) else {
                return false;
            };
            let q = self.view.to_design(rect, start.unwrap_or_default());
            self.begin_corner_drag(path, c, q);
            return self.path_edit.drag.is_some();
        }
        if resp.clicked() {
            let Some(c) = at(self, resp.interact_pointer_pos()) else {
                // The Selection tool's click: no corner stays picked.
                self.path_edit.selected.clear();
                return false;
            };
            let picked = &mut self.path_edit.selected;
            if mods.shift {
                match picked.iter().position(|x| *x == c) {
                    Some(k) => {
                        picked.remove(k);
                    }
                    None => picked.push(c),
                }
            } else if picked.as_slice() == [c] {
                picked.clear();
            } else {
                *picked = vec![c];
            }
            self.path_edit.picks_at = self.doc.rev();
            let picked = &self.path_edit.selected;
            self.status = match picked.len() {
                0 => tr("Drag a corner's circle to round every corner.").into(),
                1 => tr("Drag to round just this corner. Shift-click picks more; click it again for all of them.").into(),
                n => trn!("Drag to round this {n} corner.", "Drag to round these {n} corners.", n = n),
            };
            return true;
        }
        if at(self, resp.hover_pos()).is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            return true;
        }
        false
    }

    /// Canvas input and drawing for the Direct Selection tool.
    pub fn direct_canvas(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        rect: Rect,
        tol: f64,
        mods: DragMods,
    ) {
        let path = self.editable_path();
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ctx
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos())
                .unwrap_or(rect.center());
            let q = self.view.to_design(rect, start);
            match self.direct_hit(path.as_deref(), q, tol) {
                Hit::Corner(at) => self.begin_corner_drag(path.clone().unwrap(), at, q),
                Hit::Handle(at, out) => {
                    let path = (**path.as_ref().unwrap()).clone();
                    let smooth = path[at.0].anchors[at.1].is_smooth();
                    self.begin_point_drag(path, q, Grab::Handle { at, out, smooth }, None);
                }
                Hit::Anchor(a) => {
                    if !self.path_edit.selected.contains(&a) {
                        if !mods.shift {
                            self.path_edit.selected.clear();
                        }
                        self.path_edit.selected.push(a);
                    }
                    self.begin_point_drag(
                        (**path.as_ref().unwrap()).clone(),
                        q,
                        Grab::Anchors,
                        Some(a),
                    );
                }
                Hit::Segment(s, a, t) => {
                    self.press_segment((**path.as_ref().unwrap()).clone(), (s, a, t), q, mods);
                }
                // Shift on another object, its fill or its outline: it
                // joins the selection (VectorCraft's `shift_press`,
                // Illustrator), and the drag moves them all. One that's
                // selected already stays so for the drag: it's a click
                // that lets go of it.
                Hit::Object(i) if mods.shift => {
                    if !self.sel_indices().contains(&i) {
                        self.add_to_selection(i);
                    }
                    self.begin_drag(None, q);
                }
                Hit::Object(i) => match self.outline_hit(i, q, tol) {
                    // On another path's outline: that path, its points
                    // showing, and the point or segment pressed, as if it
                    // had been selected already (VectorCraft, Illustrator).
                    Some((path, Hit::Anchor(a))) => {
                        self.set_selection(&[i]);
                        self.path_edit.line = LineSlot::None;
                        self.path_edit.line_only = false;
                        self.path_edit.route = None;
                        self.path_edit.middle = None;
                        self.path_edit.points_of = Some(self.doc.shapes[i].uid);
                        self.path_edit.selected = vec![a];
                        self.begin_point_drag((*path).clone(), q, Grab::Anchors, Some(a));
                    }
                    Some((path, Hit::Segment(s, a, t))) => {
                        self.set_selection(&[i]);
                        self.path_edit.line = LineSlot::None;
                        self.path_edit.line_only = false;
                        self.path_edit.route = None;
                        self.path_edit.middle = None;
                        self.path_edit.points_of = Some(self.doc.shapes[i].uid);
                        self.path_edit.selected.clear();
                        self.press_segment((*path).clone(), (s, a, t), q, mods);
                    }
                    // Its fill: the whole object moves, and with it the
                    // others selected, when it's one of several (as a
                    // drag on one of a selection moves the selection).
                    _ => {
                        if !self.sel_indices().contains(&i) {
                            self.set_selection(&[i]);
                            self.path_edit.selected.clear();
                        }
                        self.begin_drag(None, q);
                    }
                },
                Hit::Nothing => self.panning = true,
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            if self.path_edit.drag.is_some() {
                self.update_point_drag(q, mods);
                ctx.request_repaint();
            } else if self.drag.is_some() {
                self.update_drag(q, mods);
                ctx.request_repaint();
            }
        }
        if resp.drag_stopped() {
            self.end_point_drag();
            self.end_drag();
            self.panning = false;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            match self.direct_hit(path.as_deref(), q, tol) {
                Hit::Anchor(a) => {
                    if mods.shift {
                        if let Some(k) = self.path_edit.selected.iter().position(|x| *x == a) {
                            self.path_edit.selected.remove(k);
                        } else {
                            self.path_edit.selected.push(a);
                        }
                    } else {
                        self.path_edit.selected = vec![a];
                    }
                }
                // A corner's widget: its point, so that the next drag on
                // the widget rounds that corner alone (VectorCraft's way).
                Hit::Corner(at) => {
                    // (A rounded corner is two points: both.)
                    let points = self
                        .corners_now()
                        .map_or(Vec::new(), |c| Self::points_of_corner(c, at));
                    let sel = &mut self.path_edit.selected;
                    if !mods.shift {
                        *sel = points;
                    } else if points.iter().all(|a| sel.contains(a)) {
                        sel.retain(|a| !points.contains(a));
                    } else {
                        for a in points {
                            if !sel.contains(&a) {
                                sel.push(a);
                            }
                        }
                    }
                }
                Hit::Handle(..) => {}
                Hit::Segment(..) => self.path_edit.selected.clear(),
                // Shift-click an object: into the selection, or out of it.
                Hit::Object(i) if mods.shift => {
                    if self.sel_indices().contains(&i) {
                        self.toggle_selected(i);
                    } else {
                        self.add_to_selection(i);
                    }
                }
                Hit::Object(i) => {
                    // On its outline: the point clicked, or the segment's two.
                    let picked = match self.outline_hit(i, q, tol) {
                        Some((_, Hit::Anchor(a))) => vec![a],
                        Some((p, Hit::Segment(s, a, _))) => {
                            vec![(s, a), (s, (a + 1) % p[s].anchors.len())]
                        }
                        _ => Vec::new(),
                    };
                    self.set_selection(&[i]);
                    self.path_edit.points_of = Some(self.doc.shapes[i].uid);
                    self.path_edit.selected = picked;
                }
                Hit::Nothing => {
                    // (Editing an object's stitches: its points are let
                    // go of, not the object.)
                    if self.stitch_edit_index().is_none() {
                        self.set_selection(&[]);
                    }
                    self.path_edit.selected.clear();
                }
            }
        }
        // A double-click on an object goes into its stitches, as with the
        // Selection tool: on its fill, or on its outline between two
        // points. (Not on a point, a handle or a corner's widget, which
        // are clicked one after another; not on its direction line or the
        // connection to it; and text is text.)
        // In an object's stitches already: a double-click off the object,
        // clear of its stitches, comes back out, as it comes out of a group
        // (and out of VectorCraft's and Illustrator's isolation mode; one
        // click there only lets go of the points picked). Off the object
        // itself, not off the box round it: beside an L or in the middle of
        // a ring is outside too. (And that is all the double-click does:
        // see `canvas`, where the Selection tool handed back doesn't take
        // it for its own and go into whatever is under the pointer.)
        if resp.double_clicked()
            && !mods.shift
            && let Some(i) = self.stitch_edit_index()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            let path = self.editable_path();
            let on_object = crate::canvas::hit_test_where(&self.doc.shapes, q, tol, |k| k == i).is_some();
            if !on_object && matches!(self.direct_hit(path.as_deref(), q, tol), Hit::Nothing) {
                self.exit_stitch_edit();
            }
        } else if resp.double_clicked()
            && !mods.shift
            && self.stitch_edit_index().is_none()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            let path = self.editable_path();
            let on = match self.direct_hit(path.as_deref(), q, tol) {
                Hit::Object(i) => Some(i),
                Hit::Segment(s, ..)
                    if self.path_edit.line != LineSlot::At(s)
                        && self.path_edit.route.as_ref().is_none_or(|r| r.at != s) =>
                {
                    self.sel_index()
                }
                _ => None,
            };
            if let Some(i) = on
                && !matches!(
                    self.doc.stitches_editable(i),
                    Err(zigzag::document::NoStitchEdit::Text)
                )
            {
                self.set_selection(&[i]);
                self.enter_stitch_edit();
            }
        }
        // The hollow arrow; a square beside it over a point or handle.
        let on_point = resp.hover_pos().is_some_and(|h| {
            self.path_edit.drag.is_none()
                && self.drag.is_none()
                && self.over_point(path.as_deref(), self.view.to_design(rect, h), tol)
        });
        let _ = ctx;
        self.want_cursor(crate::cursors::Glyph::Hollow(on_point));
    }

    /// Canvas input for the Fill Angle tool on the line across the
    /// selected fill (a straight one, where the fill has just an angle):
    /// click it to add a point, drag a point or a handle to move it (the
    /// line bends with it), click a point to pick it (Delete takes it
    /// away). True when the pointer was the line's: a drag from anywhere
    /// else, the line itself between its points too, is the tool's own, a
    /// new angle (a drag across the middle of a fill is how its angle is
    /// set, and its line runs through there).
    pub(crate) fn angle_line_canvas(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        rect: Rect,
        tol: f64,
        mods: DragMods,
    ) -> bool {
        let Some(path) = self.editable_path() else {
            return false;
        };
        let hit = |s: &Self, q: P| -> Hit {
            for (a, out) in s.shown_handles(&path) {
                if path[a.0].anchors[a.1].has_handles() && (handle_pos(&path, a, out) - q).len() <= tol {
                    return Hit::Handle(a, out);
                }
            }
            if let Some(a) = bezier::hit_anchor(&path, q, tol) {
                return Hit::Anchor(a);
            }
            match bezier::hit_segment(&path, q, tol) {
                Some((s, a, t)) => Hit::Segment(s, a, t),
                None => Hit::Nothing,
            }
        };
        let mut used = false;
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ctx
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos())
                .unwrap_or(rect.center());
            let q = self.view.to_design(rect, start);
            match hit(self, q) {
                Hit::Handle(at, out) => {
                    let smooth = path[at.0].anchors[at.1].is_smooth();
                    self.begin_point_drag((*path).clone(), q, Grab::Handle { at, out, smooth }, None);
                }
                Hit::Anchor(a) => {
                    if !self.path_edit.selected.contains(&a) {
                        if !mods.shift {
                            self.path_edit.selected.clear();
                        }
                        self.path_edit.selected.push(a);
                    }
                    self.begin_point_drag((*path).clone(), q, Grab::Anchors, Some(a));
                }
                _ => {}
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && self.path_edit.drag.is_some()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.update_point_drag(self.view.to_design(rect, pos), mods);
            ctx.request_repaint();
            used = true;
        }
        if resp.drag_stopped() && self.path_edit.drag.is_some() {
            self.end_point_drag();
            used = true;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            match hit(self, self.view.to_design(rect, pos)) {
                Hit::Anchor(a) => {
                    let sel = &mut self.path_edit.selected;
                    match sel.iter().position(|x| *x == a) {
                        Some(k) if mods.shift => {
                            sel.remove(k);
                        }
                        None if mods.shift => sel.push(a),
                        _ => *sel = vec![a],
                    }
                    used = true;
                }
                Hit::Segment(s, a, t) => {
                    let mut path = (*path).clone();
                    let r = bezier::split(&mut path, s, a, t);
                    self.path_edit.selected = vec![r];
                    self.commit_path(path, tr("Added a point."));
                    used = true;
                }
                Hit::Handle(..) => used = true,
                _ => self.path_edit.selected.clear(),
            }
        }
        used || self.path_edit.drag.is_some()
    }

    /// Object `i` selected too. The one whose points show stays the one it
    /// was (its picked points with it); with nothing selected, it's this.
    fn add_to_selection(&mut self, i: usize) {
        let mut sel = self.sel_indices();
        if !sel.contains(&i) {
            sel.push(i);
            self.set_selection(&sel);
        }
    }

    /// A press on a segment of the selected path: a curved one bends (Option
    /// bends a straight one too); a straight one moves, both ends with it.
    fn press_segment(
        &mut self,
        path: BezPath,
        (s, a, t): (usize, usize, f64),
        q: P,
        mods: DragMods,
    ) {
        let b = (a + 1) % path[s].anchors.len();
        let c = path[s].cubic(a, b);
        let curved = c[1] != c[0] || c[2] != c[3];
        if curved || mods.alt {
            self.path_edit.selected.clear();
            self.begin_point_drag(path, q, Grab::Segment { s, a, t }, None);
        } else if self.path_edit.route.as_ref().is_some_and(|r| r.at == s) {
            // A straight stretch of a connection: a point pulled out of
            // it where it was pressed (its ends can't go with it).
            let mut path = path;
            let r = self.add_point(&mut path, s, a, t);
            self.path_edit.selected = vec![r];
            self.begin_point_drag(path, q, Grab::Anchors, Some(r));
        } else {
            if !mods.shift {
                self.path_edit.selected.clear();
            }
            for r in [(s, a), (s, b)] {
                if !self.path_edit.selected.contains(&r) {
                    self.path_edit.selected.push(r);
                }
            }
            self.begin_point_drag(path, q, Grab::Anchors, None);
        }
    }

    /// Whether `q` is on object `i`'s outline (not just inside it): the
    /// point or segment there, with the outline.
    fn outline_hit(&mut self, i: usize, q: P, tol: f64) -> Option<(Rc<BezPath>, Hit)> {
        let path = self.outline_of(i)?;
        if let Some(a) = bezier::hit_anchor(&path, q, tol) {
            return Some((path, Hit::Anchor(a)));
        }
        let (s, a, t) = bezier::hit_segment(&path, q, tol)?;
        Some((path, Hit::Segment(s, a, t)))
    }

    /// Canvas input for the Anchor Point tool (Shift+C), as Illustrator's:
    /// click a smooth point to make it a corner; drag from a point to pull
    /// out smooth handles; drag a handle to move it on its own (click its
    /// end to take it back in); drag a segment, straight or curved, to bend
    /// it. Shift-drag a point to move it.
    pub fn anchor_canvas(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        rect: Rect,
        tol: f64,
        mods: DragMods,
    ) {
        let path = self.editable_path();
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ctx
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos())
                .unwrap_or(rect.center());
            let q = self.view.to_design(rect, start);
            match self.direct_hit(path.as_deref(), q, tol) {
                Hit::Handle(at, out) => {
                    let grab = Grab::Handle {
                        at,
                        out,
                        smooth: false,
                    };
                    self.begin_point_drag((**path.as_ref().unwrap()).clone(), q, grab, None);
                }
                Hit::Anchor(a) if mods.shift => {
                    self.path_edit.selected = vec![a];
                    self.begin_point_drag(
                        (**path.as_ref().unwrap()).clone(),
                        q,
                        Grab::Anchors,
                        Some(a),
                    );
                }
                Hit::Anchor(a) => {
                    let path = (**path.as_ref().unwrap()).clone();
                    // From the point itself, whatever spot on it was pressed.
                    let at = path[a.0].anchors[a.1].p;
                    self.begin_point_drag(path, at, Grab::Pull { at: a }, None);
                }
                Hit::Segment(s, a, t) => {
                    self.begin_point_drag(
                        (**path.as_ref().unwrap()).clone(),
                        q,
                        Grab::Segment { s, a, t },
                        None,
                    );
                }
                Hit::Object(i) => {
                    if self.sel_index() != Some(i) {
                        self.set_selection(&[i]);
                        self.path_edit.selected.clear();
                    }
                }
                Hit::Corner(_) | Hit::Nothing => self.panning = true,
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = resp.interact_pointer_pos()
            && self.path_edit.drag.is_some()
        {
            self.update_point_drag(self.view.to_design(rect, pos), mods);
            ctx.request_repaint();
        }
        if resp.drag_stopped() {
            self.end_point_drag();
            self.panning = false;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let q = self.view.to_design(rect, pos);
            match self.direct_hit(path.as_deref(), q, tol) {
                Hit::Anchor((s, k)) => {
                    let mut path = (**path.as_ref().unwrap()).clone();
                    let a = &mut path[s].anchors[k];
                    if a.has_handles() {
                        a.h_in = a.p;
                        a.h_out = a.p;
                        self.commit_path(path, tr("Made a corner point."));
                    } else {
                        self.status = tr("Already a corner: drag from it to pull out handles.").into();
                    }
                }
                Hit::Handle((s, k), out) => {
                    // A click on a handle's end takes just that handle in.
                    let mut path = (**path.as_ref().unwrap()).clone();
                    let a = &mut path[s].anchors[k];
                    if out {
                        a.h_out = a.p;
                    } else {
                        a.h_in = a.p;
                    }
                    self.commit_path(path, tr("Took the handle in."));
                }
                Hit::Object(i) => {
                    self.set_selection(&[i]);
                    self.path_edit.selected.clear();
                }
                Hit::Nothing => {
                    // (Editing an object's stitches: its points are let
                    // go of, not the object.)
                    if self.stitch_edit_index().is_none() {
                        self.set_selection(&[]);
                    }
                    self.path_edit.selected.clear();
                }
                Hit::Segment(..) | Hit::Corner(_) => {}
            }
        }
        self.want_cursor(crate::cursors::Glyph::Convert);
    }

    /// Add Anchor Point (+) and Delete Anchor Point (-): click a path's
    /// outline to add a point there (its shape unchanged), or a point to
    /// take it out. Option swaps them while held. A path that isn't
    /// selected is picked up by the click. Dragging pans.
    pub fn point_tool_canvas(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        rect: Rect,
        tol: f64,
        alt: bool,
    ) {
        let add = (self.tool == Tool::AddAnchor) != alt;
        self.want_cursor(crate::cursors::Glyph::Pen(if add { "+" } else { "-" }));
        if resp.drag_started_by(egui::PointerButton::Primary) {
            self.panning = true;
        }
        if resp.drag_stopped() {
            self.panning = false;
        }
        if !resp.clicked() {
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let _ = ctx;
        let q = self.view.to_design(rect, pos);
        // On the selected path, else the one under the pointer.
        let mut path = self.editable_path();
        let on_selected = path.as_ref().is_some_and(|p| {
            if add {
                bezier::hit_segment(p, q, tol).is_some()
            } else {
                bezier::hit_anchor(p, q, tol).is_some()
            }
        });
        if !on_selected && self.stitch_edit_index().is_none() {
            let hit = crate::canvas::hit_test(&self.doc.shapes, q, tol).map(|i| self.shape_of(i));
            match hit {
                Some(i) if self.sel_index() != Some(i) => {
                    self.set_selection(&[i]);
                    self.path_edit.selected.clear();
                    path = self.editable_path();
                }
                _ => {}
            }
        }
        let Some(path) = path else {
            self.status = if self.sel_index().is_some() {
                tr("This object has no points to edit.").into()
            } else if add {
                tr("Click a path's outline to add a point.").into()
            } else {
                tr("Click a path's point to delete it.").into()
            };
            return;
        };
        let mut path = (*path).clone();
        if add {
            if let Some((s, a, t)) = bezier::hit_segment(&path, q, tol) {
                let r = self.add_point(&mut path, s, a, t);
                self.path_edit.selected = vec![r];
                self.commit_path(path, tr("Added a point."));
            } else {
                self.status = tr("Click on the outline to add a point there.").into();
            }
        } else if let Some(a) = bezier::hit_anchor(&path, q, tol) {
            if self.locked(&path, a) {
                self.status = locked_end();
                return;
            }
            self.delete_points(&mut path, &[a]);
            self.path_edit.selected.clear();
            self.commit_path(path, tr("Deleted a point."));
        } else {
            self.status = tr("Click on a point to delete it.").into();
        }
    }

    /// What Option lends the Pen over the selected path: the Anchor Point
    /// tool's handle (moves alone) or segment (bends) under `q`.
    pub(crate) fn alt_reshape_hit(&mut self, q: P, tol: f64) -> Option<bool> {
        let path = self.editable_path()?;
        self.path_edit.show_all = true;
        match self.direct_hit(Some(&path), q, tol) {
            Hit::Handle(..) => Some(true),
            Hit::Segment(..) => Some(false),
            _ => None,
        }
    }

    /// Start that gesture: true when it began.
    pub(crate) fn alt_reshape_begin(&mut self, q: P, tol: f64) -> bool {
        let Some(path) = self.editable_path() else {
            return false;
        };
        self.path_edit.show_all = true;
        match self.direct_hit(Some(&path), q, tol) {
            Hit::Handle(at, out) => {
                let grab = Grab::Handle {
                    at,
                    out,
                    smooth: false,
                };
                self.begin_point_drag((*path).clone(), q, grab, None);
                true
            }
            Hit::Segment(s, a, t) => {
                self.begin_point_drag((*path).clone(), q, Grab::Segment { s, a, t }, None);
                true
            }
            _ => false,
        }
    }

    /// Follow the pointer (smooth points stay smooth while bending).
    pub(crate) fn alt_reshape_drag(&mut self, q: P, shift: bool) {
        let mods = DragMods {
            shift,
            alt: false,
            snap: self.prefs.smart_guides,
            tol: 0.0,
        };
        self.update_point_drag(q, mods);
    }

    /// Finish it. A click without moving on a handle's end takes it in.
    pub(crate) fn alt_reshape_end(&mut self, moved: bool) {
        if !moved && let Some(d) = self.path_edit.drag.take() {
            if let Grab::Handle {
                at: (s, k), out, ..
            } = d.grab
            {
                let mut path = d.base_path;
                let a = &mut path[s].anchors[k];
                if out {
                    a.h_out = a.p;
                } else {
                    a.h_in = a.p;
                }
                self.commit_path(path, tr("Took the handle in."));
            }
            return;
        }
        self.end_point_drag();
    }

    /// The selected objects' points as small filled squares (Selection
    /// tool). Skipped past a few thousand points, where they'd be a smear.
    pub fn draw_selected_points(&mut self, painter: &egui::Painter, rect: Rect, color: Color32) {
        const MOST: usize = 4000;
        let mut shown = 0;
        for i in self.sel_indices() {
            // Text is text, not its letters' outlines: a box, no points
            // (Direct Selection, or Create Outlines, is the way to its paths).
            if self.doc.lettering(i).is_some() {
                continue;
            }
            let Some(path) = self.outline_of(i) else {
                continue;
            };
            let n: usize = path.iter().map(|sp| sp.anchors.len()).sum();
            shown += n;
            if shown > MOST {
                return;
            }
            for sp in path.iter() {
                for a in &sp.anchors {
                    let c = self.view.to_screen(rect, a.p);
                    if rect.contains(c) {
                        painter.rect_filled(
                            Rect::from_center_size(c, Vec2::splat(5.0)),
                            0.0,
                            color,
                        );
                    }
                }
            }
        }
    }

    /// Outline, anchors and handles of the object being edited.
    pub fn draw_path_edit(&mut self, painter: &egui::Painter, rect: Rect) {
        // (Nor under a Distort & Transform window, which previews another
        // outline than the file's.)
        if self.drag.is_some() || self.layout.distort_dialog.is_some() {
            return;
        }
        let Some(path) = self.editable_path() else {
            return;
        };
        // (Stitches being edited: needle points along their thread.)
        if self.stitch_edit_index().is_some() {
            self.draw_stitch_edit(painter, rect, &path);
            return;
        }
        let to = |p: P| self.view.to_screen(rect, p);
        // (A fill's direction line, in its own colour and with its arrow.)
        let line_at = match self.path_edit.line {
            LineSlot::At(n) => Some(n),
            _ => None,
        };
        // (And the connection the thread is sewn to it by, as connections
        // are drawn.)
        let route_at = self.path_edit.route.as_ref().map(|r| r.at);
        // (Neither, while points of the outline are dragged: they're out
        // of the way from the first of them picked, see `with_line`.)
        let shown = match [line_at, route_at].into_iter().flatten().min() {
            Some(n) if !self.path_edit.selected.is_empty() && self.path_edit.selected.iter().all(|&(s, _)| s < n) => n,
            _ => path.len(),
        };
        // Each subpath as one line, a curve sampled by its size on screen.
        for (s, sp) in path.iter().enumerate().take(shown) {
            let mut pts: Vec<Pos2> = Vec::new();
            for (a, b) in sp.segments() {
                let c = sp.cubic(a, b);
                let reach = (to(c[0]) - to(c[1])).length()
                    + (to(c[1]) - to(c[2])).length()
                    + (to(c[2]) - to(c[3])).length();
                let straight = c[1] == c[0] && c[2] == c[3];
                let n = if straight {
                    1
                } else {
                    ((reach / 6.0).ceil() as usize).clamp(2, 24)
                };
                let s = bezier::sample(&c, n);
                let skip = usize::from(!pts.is_empty());
                pts.extend(s.into_iter().skip(skip).map(to));
            }
            if pts.len() >= 2 && line_at == Some(s) {
                crate::app::draw_line_arrow(painter, &pts, Stroke::new(2.0, LINE_COLOR));
                // (A straight one is the fill's angle: rows have no
                // direction, so it points both ways.)
                if self.path_edit.middle.is_some() && self.path_edit.drag.is_none() {
                    let back: Vec<Pos2> = pts.iter().rev().copied().collect();
                    crate::app::draw_line_arrow(painter, &back, Stroke::new(2.0, LINE_COLOR));
                }
            } else if pts.len() >= 2 && route_at == Some(s) {
                crate::app::draw_route(painter, &pts);
            } else if pts.len() >= 2 {
                painter.add(egui::Shape::line(pts, Stroke::new(1.0, BLUE)));
            }
        }
        for ((s, k), out) in self.shown_handles(&path) {
            let a = to(path[s].anchors[k].p);
            let h = to(handle_pos(&path, (s, k), out));
            painter.line_segment([a, h], Stroke::new(1.0, BLUE));
            painter.circle_filled(h, 3.0, BLUE);
        }
        let selected: std::collections::HashSet<AnchorRef> =
            self.path_edit.selected.iter().copied().collect();
        let seen = rect.expand(4.0);
        for (s, sp) in path.iter().enumerate().take(shown) {
            for (k, a) in sp.anchors.iter().enumerate() {
                let c = to(a.p);
                if !seen.contains(c) {
                    continue;
                }
                // (A connection's ends are drawn with it: they aren't
                // points to take hold of.)
                if route_at == Some(s) && (k == 0 || k + 1 == sp.anchors.len()) {
                    continue;
                }
                let r = Rect::from_center_size(c, Vec2::splat(6.0));
                if selected.contains(&(s, k)) {
                    painter.rect_filled(r, 0.0, BLUE);
                } else {
                    painter.rect_filled(r, 0.0, Color32::WHITE);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
                }
            }
        }
        // The connection's straight stretches, each with a point at its
        // middle to pull out (not while something's being dragged).
        if let Some(n) = route_at.filter(|&n| n < shown && self.path_edit.drag.is_none())
            && let Some(sp) = path.get(n)
        {
            for (a, m) in route_middles(sp) {
                let b = (a + 1) % sp.anchors.len();
                let c = to(m);
                if seen.contains(c) && middle_has_room(to(sp.anchors[a].p), to(sp.anchors[b].p)) {
                    draw_route_middle(painter, c);
                }
            }
        }
        if !self.path_edit.line_only {
            self.draw_corner_widgets(painter, rect);
        }
    }

    /// The Selection tool's corner widgets, on the one shape selected.
    pub fn draw_select_corners(&mut self, painter: &egui::Painter, rect: Rect) {
        if self.path_edit.drag.is_none() && (self.drag.is_some() || !self.select_corners()) {
            return;
        }
        if self.editable_path().is_some() {
            self.draw_corner_widgets(painter, rect);
        }
    }

    /// Corner widgets: a ringed dot inside each corner to drag (filled in
    /// when the Selection tool has picked that corner); while one is
    /// dragged, the radius beside the pointer instead.
    fn draw_corner_widgets(&self, painter: &egui::Painter, rect: Rect) {
        let Some(d) = &self.path_edit.drag else {
            let picked: &[AnchorRef] = if self.tool == Tool::Select {
                &self.path_edit.selected
            } else {
                &[]
            };
            // As heavy as the lines of the icons: a whole number of pixels.
            let line = crate::icons::line_width(9.0, painter.ctx().pixels_per_point());
            for (c, w) in self.corner_widgets() {
                let w = self.view.to_screen(rect, w);
                let (fill, ink) = if picked.contains(&c.at_ref) {
                    (BLUE, Color32::WHITE)
                } else {
                    (Color32::WHITE, BLUE)
                };
                painter.circle_filled(w, 4.5, fill);
                painter.circle_stroke(w, 4.5, Stroke::new(line, BLUE));
                painter.circle_filled(w, 1.5, ink);
            }
            return;
        };
        if let Some(r) = d.radius
            && let Some(pos) = painter.ctx().pointer_latest_pos()
        {
            crate::view_tools::label(
                painter,
                pos + Vec2::new(14.0, 14.0),
                tr!("Radius {radius}", radius = crate::units::fmt(r)),
            );
        }
    }

    /// Take the selected points out of the path being edited (the Delete
    /// key, and the needle points' menu). False when there's no path.
    pub(crate) fn delete_selected_points(&mut self) -> bool {
        let Some(path) = self.editable_path() else {
            return false;
        };
        let mut path = (*path).clone();
        self.path_edit.selected.retain(|&r| {
            !self.path_edit.route.as_ref().is_some_and(|x| {
                x.at == r.0 && (r.1 == 0 || r.1 + 1 == path[r.0].anchors.len())
            })
        });
        let n = self.path_edit.selected.len();
        if n == 0 {
            self.status = locked_end();
            return true;
        }
        let gone = std::mem::take(&mut self.path_edit.selected);
        self.delete_points(&mut path, &gone);
        self.commit_path(path, &trn!("Deleted {n} point.", "Deleted {n} points.", n = n));
        true
    }

    /// Keys for the Direct Selection tool: Delete removes the selected
    /// points, arrows nudge them, Esc deselects them. True when used.
    pub fn direct_keys(&mut self, ctx: &egui::Context) -> bool {
        if !matches!(self.tool, Tool::Direct | Tool::Angle)
            || ctx.egui_wants_keyboard_input()
            || self.path_edit.selected.is_empty()
            // (The stitch-out bar with the keyboard: the arrows are its.)
            || crate::stitch_bar::has_keys(ctx)
        {
            return false;
        }
        let (del, esc, nudge) = ctx.input_mut(|i| {
            let del = i.consume_key(egui::Modifiers::NONE, Key::Backspace)
                || i.consume_key(egui::Modifiers::NONE, Key::Delete);
            let esc = i.consume_key(egui::Modifiers::NONE, Key::Escape);
            let step = if i.modifiers.shift { 50.0 } else { 5.0 };
            let mut d = P::default();
            for (k, v) in [
                (Key::ArrowLeft, P::new(-step, 0.0)),
                (Key::ArrowRight, P::new(step, 0.0)),
                (Key::ArrowUp, P::new(0.0, -step)),
                (Key::ArrowDown, P::new(0.0, step)),
            ] {
                if i.consume_key(egui::Modifiers::NONE, k)
                    || i.consume_key(egui::Modifiers::SHIFT, k)
                {
                    d = d + v;
                }
            }
            (del, esc, d)
        });
        if esc {
            self.path_edit.selected.clear();
            return true;
        }
        if del {
            return self.delete_selected_points();
        }
        let Some(path) = self.editable_path() else {
            return false;
        };
        if nudge.len() > 0.0 {
            let mut path = (*path).clone();
            for &(s, k) in &self.path_edit.selected {
                if self.locked(&path, (s, k)) {
                    continue;
                }
                let a = &mut path[s].anchors[k];
                a.p = a.p + nudge;
                a.h_in = a.h_in + nudge;
                a.h_out = a.h_out + nudge;
            }
            self.commit_path(path, tr("Nudged points."));
            return true;
        }
        false
    }

    /// The Pen over a selected object: on its outline, add a point; on a
    /// point, delete it, or with Option turn it corner ↔ smooth. True when
    /// the click was used that way.
    pub fn pen_edits_selected(&mut self, q: P, tol: f64, alt: bool) -> bool {
        let Some(path) = self.editable_path() else {
            return false;
        };
        if let Some((s, k)) = bezier::hit_anchor(&path, q, tol) {
            if self.locked(&path, (s, k)) {
                self.status = locked_end();
                return true;
            }
            let mut path = (*path).clone();
            if alt {
                let a = &mut path[s].anchors[k];
                if a.has_handles() {
                    a.h_in = a.p;
                    a.h_out = a.p;
                } else {
                    bezier::auto_smooth(&mut path[s], k);
                }
                self.commit_path(path, tr("Converted the point."));
            } else {
                self.delete_points(&mut path, &[(s, k)]);
                self.path_edit.selected.clear();
                self.commit_path(path, tr("Deleted a point."));
            }
            return true;
        }
        if !alt && let Some((s, a, t)) = bezier::hit_segment(&path, q, tol) {
            let mut path = (*path).clone();
            let r = self.add_point(&mut path, s, a, t);
            self.path_edit.selected = vec![r];
            self.commit_path(path, tr("Added a point."));
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shape_bounds;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::path::PathBuf;
    use zigzag::document::Document;
    use zigzag::geom::{rotate_about, scale_about, translation};

    fn studio() -> Harness<'static, Studio> {
        let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(path), None),
            );
        h.run_steps(4);
        h
    }

    fn screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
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

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(3);
    }

    fn sun(h: &Harness<'_, Studio>) -> usize {
        h.state().names.iter().position(|n| n == "sun").unwrap()
    }

    #[test]
    fn a_broken_out_column_is_picked_inside_and_its_rails_reshaped() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
          <path id="H_satin" fill="#123456" d="M10 10 L13 10 L13 19 L27 19 L27 10 L30 10 L30 30 L27 30 L27 21 L13 21 L13 30 L10 30 Z"/>
        </svg>"##;
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut()
            .set_document(Document::from_svg(svg, "t", None).unwrap());
        h.run_steps(3);
        h.state_mut().set_selection(&[0]);
        h.state_mut().break_into_columns_selected();
        h.run_steps(3);
        let n = h.state().doc.shapes.len();
        assert!(n >= 3, "{n} columns");
        // In the middle of a column, nowhere near its rails' lines: halfway
        // across it, halfway along. (Not the middle of its bounds, which a
        // column that turns a corner needn't cover.)
        let inside = match &h.state().doc.shapes[0].geometry {
            Geometry::Stroke { lines, .. } if lines.len() >= 2 => {
                let mid = |l: &[P]| l[0].lerp(l[l.len() - 1], 0.5);
                mid(&lines[0].0).lerp(mid(&lines[1].0), 0.5)
            }
            _ => shape_bounds(&h.state().doc.shapes[0]).center(),
        };
        let at = screen(&h, inside);
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        click(&mut h, at);
        assert_eq!(
            h.state().sel_indices(),
            (0..n).collect::<Vec<_>>(),
            "the group, as a group is"
        );
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![0], "the column itself");
        // Its rails are a few points each, to drag.
        let path = h.state_mut().editable_path().expect("its rails and rungs");
        assert!(
            path[0].anchors.len() <= 4 && path[1].anchors.len() <= 4,
            "{:?}",
            path.iter().map(|sp| sp.anchors.len()).collect::<Vec<_>>()
        );
        let a = path[0].anchors[0].p;
        let was = h.state().doc.shapes.clone();
        let undo = h.state().undo.len();
        let from = screen(&h, a);
        drag(&mut h, from, from + Vec2::new(30.0, 0.0));
        let now = &h.state().doc.shapes;
        assert_ne!(
            format!("{:?}", now[0].geometry),
            format!("{:?}", was[0].geometry),
            "reshaped"
        );
        assert!(
            (1..n).all(|k| format!("{:?}", now[k].geometry) == format!("{:?}", was[k].geometry)),
            "the others as they were"
        );
        assert_eq!(now[0].params.rails, Some((1, 2)), "still two rails");
        assert_eq!(h.state().undo.len(), undo + 1);
    }

    #[test]
    fn direct_selection_drags_a_point_and_its_handles() {
        let mut h = studio();
        h.key_press(Key::A);
        h.run_steps(1);
        assert_eq!(h.state().tool, Tool::Direct);
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.run_steps(2);
        let path = h.state_mut().editable_path().expect("a circle is editable");
        assert_eq!(path[0].anchors.len(), 4);
        let b0 = shape_bounds(&h.state().doc.shapes[i]);
        // The rightmost point, dragged 3 mm further right.
        let right = path[0]
            .anchors
            .iter()
            .max_by(|a, b| a.p.x.total_cmp(&b.p.x))
            .unwrap()
            .p;
        let from = screen(&h, right);
        let to = screen(&h, right + P::new(30.0, 0.0));
        drag(&mut h, from, to);
        let i = sun(&h);
        let b1 = shape_bounds(&h.state().doc.shapes[i]);
        assert!(b1.max.x > b0.max.x + 25.0, "{} → {}", b0.max.x, b1.max.x);
        assert!((b1.min.x - b0.min.x).abs() < 0.5, "the other side stays");
        assert_eq!(h.state().undo.len(), 1);
        assert_eq!(h.state().path_edit.selected.len(), 1);

        // Its handle: drag it up; the point stays smooth.
        let path = h.state_mut().editable_path().unwrap();
        let (s, k) = h.state().path_edit.selected[0];
        let a = path[s].anchors[k];
        let (from, to) = (
            screen(&h, a.h_out),
            screen(&h, a.h_out + P::new(0.0, -20.0)),
        );
        drag(&mut h, from, to);
        let path = h.state_mut().editable_path().unwrap();
        let a2 = path[s].anchors[k];
        assert!(a2.h_out != a.h_out && a2.is_smooth(), "{a2:?}");
        assert_eq!(h.state().undo.len(), 2);

        // Delete removes the point.
        h.key_press(Key::Backspace);
        h.run_steps(3);
        assert_eq!(h.state_mut().editable_path().unwrap()[0].anchors.len(), 3);
        assert!(
            h.state().doc.shapes.iter().any(|s| s.label.contains("sun")),
            "still there"
        );
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state_mut().editable_path().unwrap()[0].anchors.len(), 4);
    }

    #[test]
    fn the_pen_adds_and_deletes_points_on_the_selection() {
        let mut h = studio();
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.key_press(Key::P);
        h.run_steps(2);
        let path = h.state_mut().editable_path().unwrap();
        let c = path[0].cubic(0, 1);
        let mid = bezier::cubic_at(&c, 0.5);
        let at = screen(&h, mid);
        click(&mut h, at);
        assert_eq!(
            h.state_mut().editable_path().unwrap()[0].anchors.len(),
            5,
            "added"
        );
        assert!(h.state().view_tools.pen.is_empty(), "not a new drawing");
        click(&mut h, at);
        assert_eq!(
            h.state_mut().editable_path().unwrap()[0].anchors.len(),
            4,
            "deleted"
        );
    }

    #[test]
    fn the_pen_draws_curves() {
        let mut h = studio();
        h.state_mut().set_selection(&[]);
        h.key_press(Key::P);
        h.run_steps(1);
        let n = h.state().doc.shapes.len();
        let r = h.state().canvas_rect;
        let a = r.center() + Vec2::new(-200.0, 300.0);
        let b = r.center() + Vec2::new(200.0, 300.0);
        // Click-drag at the first point pulls out a handle: a curve.
        drag(&mut h, a, a + Vec2::new(0.0, 80.0));
        click(&mut h, b);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().doc.shapes.len(), n + 1);
        let path = h.state_mut().editable_path().unwrap();
        assert!(path[0].anchors[0].has_handles(), "{path:?}");
        let new = &h.state().doc.shapes[h.state().sel_index().unwrap()];
        let bb = shape_bounds(new);
        let low = h.state().view.to_design(r, a).y;
        assert!(bb.max.y > low + 10.0, "it bulges below the straight line");
        assert!(h.state().doc.to_svg().unwrap().contains(" C"));
    }

    #[test]
    fn dragging_a_curved_segment_bends_it_under_the_pointer() {
        let mut h = studio();
        h.state_mut().prefs.smart_guides = false;
        h.key_press(Key::A);
        h.run_steps(1);
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.run_steps(2);
        let path = h.state_mut().editable_path().unwrap();
        let c = path[0].cubic(0, 1);
        let mid = bezier::cubic_at(&c, 0.5);
        let out = (mid - (c[0] + c[3]) * 0.5).norm() * 20.0;
        let (from, to) = (screen(&h, mid), screen(&h, mid + out));
        drag(&mut h, from, to);
        let after = h.state_mut().editable_path().unwrap();
        // The ends stay; the middle of the curve follows the pointer.
        assert_eq!(after[0].anchors[0].p, path[0].anchors[0].p);
        assert_eq!(after[0].anchors[1].p, path[0].anchors[1].p);
        let moved = bezier::cubic_at(&after[0].cubic(0, 1), 0.5);
        assert!(moved.dist(mid + out) < 2.0, "{moved:?} vs {:?}", mid + out);
        // Smooth points stay smooth.
        assert!(after[0].anchors[0].is_smooth() && after[0].anchors[1].is_smooth());
        assert_eq!(h.state().undo.len(), 1, "one undo step");
    }

    fn square() -> Harness<'static, Studio> {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect id="sq" x="20" y="20" width="60" height="60" fill="#c00"/></svg>"##;
        let doc = Document::from_svg(svg, "sq", None).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().set_document(doc);
        h.run_steps(3);
        h
    }

    #[test]
    fn dragging_a_corner_widget_rounds_the_corners() {
        let mut h = square();
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let widgets = widgets(&mut h);
        assert_eq!(widgets.len(), 4, "a widget in every corner");
        let (c, w) = widgets[0];
        // Drag it 5 mm further into the corner, along the bisector.
        let inward = (c.u + c.v).norm() * 50.0;
        let (from, to) = (screen(&h, w), screen(&h, w + inward));
        drag(&mut h, from, to);
        let after = h.state_mut().editable_path().unwrap();
        assert_eq!(after[0].anchors.len(), 8, "all four corners cut");
        assert!(
            bezier::path_corners(&after).is_empty(),
            "no sharp corners left"
        );
        assert_eq!(h.state().undo.len(), 1);
    }

    /// The corner widgets showing on the selected object.
    fn widgets(h: &mut Harness<'_, Studio>) -> Vec<(bezier::Corner, P)> {
        h.state_mut().editable_path().unwrap();
        h.state().corner_widgets()
    }

    /// The radius each corner of object `i` is rounded with, in anchor order.
    fn radii(h: &Harness<'_, Studio>, i: usize) -> Vec<f64> {
        h.state().doc.live_corners(i).unwrap().radii.concat()
    }

    /// How far the nearest stitch is from `p`.
    fn nearest_stitch(h: &Harness<'_, Studio>, p: P) -> f64 {
        h.state()
            .design
            .blocks
            .iter()
            .flat_map(|b| &b.runs)
            .flat_map(|r| &r.pts)
            .map(|q| q.dist(p))
            .fold(f64::INFINITY, f64::min)
    }

    fn ring_len(h: &Harness<'_, Studio>, i: usize) -> usize {
        match &h.state().doc.shapes[i].geometry {
            Geometry::Fill { rings, .. } => rings[0].len(),
            Geometry::Stroke { lines, .. } => lines[0].0.len(),
        }
    }

    const NO_MODS: DragMods = DragMods {
        shift: false,
        alt: false,
        snap: false,
        tol: 0.0,
    };

    /// A drag of the widget at `at` by `by` along its corner's bisector
    /// (towards the middle of the shape when positive), in design units.
    fn pull(h: &mut Harness<'_, Studio>, (c, at): (bezier::Corner, P), by: f64) {
        let (from, to) = (screen(h, at), screen(h, at + (c.u + c.v).norm() * by));
        drag(h, from, to);
    }

    #[test]
    fn the_selection_tool_rounds_every_corner_from_one_widget() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::Select);
        let w = widgets(&mut h);
        assert_eq!(w.len(), 4, "a widget in every corner");
        let (c, at) = w[0];
        assert!(nearest_stitch(&h, c.at) < 8.0, "stitches reach the corner");
        // 5 mm further into the corner, along the bisector.
        let inward = (c.u + c.v).norm() * 50.0;
        let (from, to) = (screen(&h, at), screen(&h, at + inward));
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        h.hover_at(from + (to - from) * 0.5);
        h.run_steps(2);
        // Halfway: the shape and its stitches show it, the SVG waits.
        assert!(h.state().path_edit.drag.is_some());
        assert!(ring_len(&h, 0) > 4, "the shape previews the rounds");
        assert!(!h.state().dirty, "and its stitches are planned from it");
        assert!(nearest_stitch(&h, c.at) > 3.0, "they've left the corner");
        assert!(h.state().undo.is_empty(), "nothing committed yet");
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 4);
        assert!(h.state().path_edit.drag.as_ref().unwrap().radius.unwrap() > 10.0);
        // Held still, nothing is planned again.
        let plans = h.state().replans;
        h.run_steps(3);
        assert_eq!(h.state().replans, plans, "no plan per frame held");
        h.hover_at(to);
        h.run_steps(1);
        h.drop_at(to);
        h.run_steps(3);
        let after = h.state().doc.edit_path(0).unwrap();
        assert_eq!(after[0].anchors.len(), 8, "all four corners cut");
        assert!(bezier::path_corners(&after).is_empty());
        // Each cut starts 3.5 mm (50 / √2) along its side.
        let r = 50.0 / 2f64.sqrt();
        assert!(
            after[0]
                .anchors
                .iter()
                .any(|a| a.p.dist(c.at + c.u * r) < 0.5),
            "{after:?}"
        );
        assert_eq!(h.state().undo.len(), 1, "one undo step");
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(h.state().sel_index(), Some(0), "still selected");
        // Undo: square again, in the SVG and in the shape.
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 4);
        assert_eq!(ring_len(&h, 0), 4);
        assert!(nearest_stitch(&h, c.at) < 8.0);
    }

    #[test]
    fn rounded_corners_keep_their_widgets_and_round_more_or_less() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let w = widgets(&mut h);
        pull(&mut h, w[0], 50.0);
        let r = 50.0 / 2f64.sqrt();
        for got in radii(&h, 0) {
            assert!((got - r).abs() < 0.5, "{got} for {r}");
        }
        // The widgets are still there, each at the centre of its round.
        let w = widgets(&mut h);
        assert_eq!(w.len(), 4, "a rounded corner keeps its widget");
        let (c, at) = w[0];
        let centre = c.at + (c.u + c.v).norm() * (r * 2f64.sqrt());
        assert!(at.dist(centre) < 1.0, "{at:?} vs {centre:?}");
        // Further in: rounder, from the radius they had.
        pull(&mut h, w[0], 30.0);
        let more = r + 30.0 / 2f64.sqrt();
        for got in radii(&h, 0) {
            assert!((got - more).abs() < 0.5, "{got} for {more}");
        }
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 8);
        assert_eq!(h.state().undo.len(), 2);
        // Back out past the corner: sharp again, a plain square.
        let w = widgets(&mut h);
        pull(&mut h, w[2], -200.0);
        assert_eq!(radii(&h, 0), vec![0.0; 4]);
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 4);
        assert!(!h.state().doc.to_svg().unwrap().contains("data-tl-corners"));
        assert_eq!(widgets(&mut h).len(), 4);
        assert_eq!(h.state().undo.len(), 3);
        // As far in as it goes: each corner takes half its sides, no more.
        let w = widgets(&mut h);
        pull(&mut h, w[0], 2000.0);
        for got in radii(&h, 0) {
            assert!((got - 300.0).abs() < 0.5, "{got}");
        }
        assert_eq!(widgets(&mut h).len(), 4, "a circle now, still four corners");
    }

    #[test]
    fn live_corners_come_back_from_the_file_and_follow_the_shape() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let w = widgets(&mut h);
        pull(&mut h, w[0], 50.0);
        let r = 50.0 / 2f64.sqrt();
        // Saved and opened again.
        let svg = h.state().doc.to_svg().unwrap();
        let again = Document::from_svg(&svg, "sq", None).unwrap();
        let live = again.live_corners(0).unwrap();
        assert_eq!(live.base[0].anchors.len(), 4);
        assert!(
            live.radii[0].iter().all(|x| (x - r).abs() < 0.5),
            "{live:?}"
        );
        // Moved, turned and scaled evenly, they're the same corners.
        let s = h.state_mut();
        s.transform_selected(translation(P::new(40.0, -25.0)), "Moved");
        s.transform_selected(rotate_about(P::new(0.0, 0.0), 30.0), "Rotated");
        s.transform_selected(scale_about(P::new(0.0, 0.0), 0.5, 0.5), "Resized");
        h.run_steps(2);
        for got in radii(&h, 0) {
            assert!((got - r / 2.0).abs() < 0.3, "{got}");
        }
        assert_eq!(widgets(&mut h).len(), 4);
        // A copy has them too.
        h.state_mut().run_action(crate::commands::Action::Duplicate);
        h.run_steps(2);
        let copy = h.state().sel_index().unwrap();
        assert_ne!(copy, 0);
        assert!(radii(&h, copy).iter().all(|x| (x - r / 2.0).abs() < 0.3));
        // Stretched, its corners stay round (not squashed with it), and
        // live: the outline is the stretched one, cut again.
        let was = bezier::bounds(&h.state().doc.live_corners(copy).unwrap().base);
        h.state_mut()
            .transform_selected(scale_about(P::new(0.0, 0.0), 2.0, 1.0), "Resized");
        h.run_steps(2);
        let i = h.state().sel_index().unwrap();
        let live = h.state().doc.live_corners(i).unwrap();
        let b = bezier::bounds(&live.base);
        assert!((b.width() - was.width() * 2.0).abs() < 0.5, "{b:?}");
        assert!((b.height() - was.height()).abs() < 0.5, "{b:?}");
        let want = r / 2.0 * 2f64.sqrt();
        assert!(
            live.radii[0].iter().all(|x| (x - want).abs() < 0.3),
            "{live:?}"
        );
        let drawn = h.state().doc.edit_path(i).unwrap();
        assert_eq!(drawn[0].anchors.len(), 8);
        let corner = live.base[0].anchors[0].p;
        let near: Vec<f64> = drawn[0]
            .anchors
            .iter()
            .map(|a| a.p.dist(corner))
            .filter(|d| *d < want * 1.5)
            .collect();
        assert_eq!(near.len(), 2, "{near:?}");
        assert!(
            (near[0] - near[1]).abs() < 0.05,
            "a round, not an oval: {near:?}"
        );
        assert_eq!(widgets(&mut h).len(), 4);
        // A path whose points were edited some other way is a plain path,
        // its rounds ordinary points.
        h.state_mut().set_selection(&[0]);
        let mut path = h.state().doc.edit_path(0).unwrap();
        path[0].anchors[0].p.x += 5.0;
        h.state_mut().structural(|d| d.set_path(0, &path)).unwrap();
        h.run_steps(2);
        assert_eq!(radii(&h, 0), vec![0.0; 8]);
        let svg = h.state().doc.to_svg().unwrap();
        assert_eq!(svg.matches("data-tl-corners").count(), 1, "the copy's");
    }

    #[test]
    fn a_path_changed_behind_its_corners_is_a_plain_path() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let w = widgets(&mut h);
        pull(&mut h, w[0], 50.0);
        // Another program rewrote the path and kept the attribute.
        let svg = h.state().doc.to_svg().unwrap();
        assert!(svg.contains("data-tl-corners"));
        let d = svg
            .split(" d=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let other = svg.replace(d, "M 20 20 L 80 20 L 80 80 L 30 80 Z");
        let doc = Document::from_svg(&other, "sq", None).unwrap();
        let live = doc.live_corners(0).unwrap();
        assert!(live.is_plain(), "what's kept is for another outline");
        assert_eq!(live.base, doc.edit_path(0).unwrap());
    }

    #[test]
    fn a_clicked_widget_rounds_its_corner_alone() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let w = widgets(&mut h);
        let (c, at) = w[1];
        // A click picks the corner; every widget still shows.
        let on = screen(&h, at);
        click(&mut h, on);
        assert_eq!(h.state().path_edit.selected, vec![c.at_ref]);
        assert_eq!(widgets(&mut h).len(), 4);
        assert!(h.state().undo.is_empty(), "a click changes nothing");
        assert_eq!(h.state().sel_index(), Some(0));
        pull(&mut h, w[1], 50.0);
        let after = h.state().doc.edit_path(0).unwrap();
        assert_eq!(after[0].anchors.len(), 5, "one corner cut");
        let r = 50.0 / 2f64.sqrt();
        let got = radii(&h, 0);
        assert!((got[1] - r).abs() < 0.5 && got[0] + got[2] + got[3] == 0.0);
        assert_eq!(h.state().undo.len(), 1);
        // It stays picked: the next drag is its own again.
        assert_eq!(h.state().path_edit.selected, vec![c.at_ref]);
        let w = widgets(&mut h);
        assert_eq!(w.len(), 4);
        pull(&mut h, w[1], 20.0);
        let got = radii(&h, 0);
        assert!(got[1] > r + 10.0 && got[0] + got[2] + got[3] == 0.0);

        // With one picked, a drag on another's widget rounds that one.
        pull(&mut h, w[3], 30.0);
        let now = radii(&h, 0);
        assert!((now[3] - 30.0 / 2f64.sqrt()).abs() < 0.5, "{now:?}");
        assert_eq!((now[0], now[1], now[2]), (0.0, got[1], 0.0));
        assert_eq!(h.state().path_edit.selected, vec![w[3].0.at_ref]);

        // Shift-click picks another as well; again lets go of it.
        let w = widgets(&mut h);
        let on = screen(&h, w[0].1);
        let shift_click = |h: &mut Harness<'_, Studio>, at: Pos2| {
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
            click(h, at);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
        };
        shift_click(&mut h, on);
        assert_eq!(
            h.state().path_edit.selected,
            vec![w[3].0.at_ref, w[0].0.at_ref]
        );
        // Both round together, to the radius of the one dragged.
        pull(&mut h, w[0], 40.0);
        let now = radii(&h, 0);
        assert!((now[0] - 40.0 / 2f64.sqrt()).abs() < 0.5, "{now:?}");
        assert!((now[3] - now[0]).abs() < 1e-6, "{now:?}");
        assert_eq!((now[1], now[2]), (got[1], 0.0));

        // A click on the only one picked lets go of it; so does a click
        // on the shape, and deselecting.
        let w = widgets(&mut h);
        let on = screen(&h, w[2].1);
        click(&mut h, on);
        assert_eq!(h.state().path_edit.selected, vec![w[2].0.at_ref]);
        click(&mut h, on);
        assert!(h.state().path_edit.selected.is_empty());
        click(&mut h, on);
        let middle = screen(&h, P::new(0.0, 0.0));
        click(&mut h, middle);
        assert!(h.state().path_edit.selected.is_empty());
        assert_eq!(h.state().sel_index(), Some(0));
        click(&mut h, on);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        assert!(h.state().path_edit.selected.is_empty());
        // None picked: every corner takes the radius of the one dragged.
        let w = widgets(&mut h);
        pull(&mut h, w[2], 60.0);
        let now = radii(&h, 0);
        assert!(now.iter().all(|x| (x - 60.0 / 2f64.sqrt()).abs() < 0.5));
    }

    #[test]
    fn a_widget_pressed_and_held_rounds_nothing() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let (c, at) = widgets(&mut h)[0];
        let path = h.state_mut().editable_path().unwrap();
        // A hair of drift (under three pixels on screen), then let go.
        let px = 10.0 / h.state().view.scale as f64;
        let s = h.state_mut();
        s.begin_corner_drag(path, c.at_ref, at);
        s.update_point_drag(at + (c.u + c.v).norm() * (2.0 * px), NO_MODS);
        assert!(s.path_edit.drag.as_ref().unwrap().radius.is_none());
        s.end_point_drag();
        assert!(s.undo.is_empty());
        assert_eq!(ring_len(&h, 0), 4);
        assert_eq!(widgets(&mut h).len(), 4);
    }

    #[test]
    fn a_big_designs_corner_drag_leaves_planning_to_the_release() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let (c, at) = widgets(&mut h)[0];
        let path = h.state_mut().editable_path().unwrap();
        let s = h.state_mut();
        // As after a slow plan: the worker's from now on.
        s.planner.slow = true;
        let plans = s.replans;
        s.begin_corner_drag(path, c.at_ref, at);
        s.update_point_drag(at + (c.u + c.v).norm() * 50.0, NO_MODS);
        s.update_point_drag(at + (c.u + c.v).norm() * 60.0, NO_MODS);
        assert_eq!(s.replans, plans, "no plan while it's dragged");
        assert!(!s.dirty, "and none asked of the worker at every move");
        assert!(ring_len(&h, 0) > 4, "the outline follows");
        let s = h.state_mut();
        s.end_point_drag();
        assert!(s.dirty, "planned when it's let go");
        assert_eq!(s.undo.len(), 1);
    }

    #[test]
    fn a_corner_drag_ends_with_its_stitches_planned() {
        // A square with an outline: one path, two objects.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect id="sq" x="20" y="20" width="60" height="60" fill="#c00" stroke="#024" stroke-width="2"/></svg>"##;
        let mut h = square();
        h.state_mut()
            .set_document(Document::from_svg(svg, "sq", None).unwrap());
        h.run_steps(3);
        assert_eq!(h.state().doc.shapes.len(), 2);
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(2);
        let w = widgets(&mut h);
        assert_eq!(w.len(), 4, "the shape and its outline are one thing");
        let (c, at) = w[0];
        // The widget stands clear of the outline's stitches (1 mm each
        // side of the path) by as much as it does of a bare edge.
        let clear = (at - c.at).dot(P::new(-c.u.y, c.u.x)).abs();
        let px = 10.0 / h.state().view.scale as f64;
        assert!(
            (clear - (10.0 + WIDGET_CLEAR_PX * px)).abs() < 0.01,
            "{clear}"
        );
        let path = h.state_mut().editable_path().unwrap();
        let was = (ring_len(&h, 0), ring_len(&h, 1));
        let s = h.state_mut();
        s.begin_corner_drag(path, c.at_ref, at);
        s.update_point_drag(at + (c.u + c.v).norm() * 50.0, NO_MODS);
        assert!(!s.dirty, "planned as it goes");
        assert!(ring_len(&h, 0) > was.0 && ring_len(&h, 1) > was.1);
        assert!(nearest_stitch(&h, c.at) > 3.0);
        // Back out to nothing: the shapes as they were, nothing to undo.
        let s = h.state_mut();
        s.update_point_drag(at - (c.u + c.v).norm() * 5.0, NO_MODS);
        s.end_point_drag();
        assert!(!s.dirty);
        assert!(s.undo.is_empty());
        assert_eq!((ring_len(&h, 0), ring_len(&h, 1)), was);
        assert!(nearest_stitch(&h, c.at) < 15.0);

        // And for real: when the drag ends, the stitches are those of the
        // document it left, before any frame is drawn.
        let path = h.state_mut().editable_path().unwrap();
        let s = h.state_mut();
        s.begin_corner_drag(path, c.at_ref, at);
        s.update_point_drag(at + (c.u + c.v).norm() * 50.0, NO_MODS);
        s.end_point_drag();
        assert!(!s.dirty, "no frame of the old stitches");
        assert_eq!(s.undo.len(), 1);
        let fresh = s.doc.plan_cached(&mut Default::default());
        assert_eq!(fresh.stitch_count(), s.design.stitch_count());
        assert!(nearest_stitch(&h, c.at) > 3.0);
        // The outline is rounded with its shape.
        assert!(ring_len(&h, 0) > was.0 && ring_len(&h, 1) > was.1);
        assert_eq!(h.state().doc.edit_path(1).unwrap()[0].anchors.len(), 8);
    }

    #[test]
    fn an_interrupted_corner_drag_leaves_the_shapes_as_they_were() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let (c, at) = widgets(&mut h)[0];
        let path = h.state_mut().editable_path().unwrap();
        let begin = |s: &mut Studio| {
            s.editable_path();
            s.begin_corner_drag(path.clone(), c.at_ref, at);
            s.update_point_drag(at + (c.u + c.v).norm() * 50.0, NO_MODS);
            assert!(s.path_edit.drag.is_some());
        };
        let ring = |d: &Document| match &d.shapes[0].geometry {
            Geometry::Fill { rings, .. } => rings[0].len(),
            Geometry::Stroke { .. } => 0,
        };
        // Another tool, by its key.
        begin(h.state_mut());
        assert!(ring(&h.state().doc) > 4);
        h.state_mut().set_tool(Tool::Hand);
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        h.state_mut().set_tool(Tool::Select);
        // An edit by a shortcut: its undo step is the square, not the
        // rounds the drag was showing.
        begin(h.state_mut());
        h.state_mut().structural(|_| Ok(())).unwrap();
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        assert_eq!(ring(h.state().undo.last().unwrap()), 4);
        // Undo: what's kept for Redo is as the file has it.
        begin(h.state_mut());
        assert!(h.state_mut().apply_history(crate::app::History::Undo));
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        assert_eq!(ring(h.state().redo.last().unwrap()), 4);
        // Escape calls it off (and leaves the shape selected).
        begin(h.state_mut());
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        assert_eq!(h.state().sel_index(), Some(0));
        // The document read afresh under it (a save writes settings into
        // the file): the drag is over, and nothing of it is left behind.
        begin(h.state_mut());
        h.state_mut().doc.shapes[0].params.spacing = Some(0.5);
        h.state_mut().doc.sync().unwrap();
        h.state_mut()
            .update_point_drag(at + (c.u + c.v).norm() * 70.0, NO_MODS);
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        // Saving ends it too: what's kept as saved is the square.
        begin(h.state_mut());
        let file = std::env::temp_dir().join(format!("zigzag-corners-{}.svg", std::process::id()));
        h.state_mut().save(Some(&file));
        let _ = std::fs::remove_file(&file);
        assert!(h.state().path_edit.drag.is_none());
        assert_eq!(ring(&h.state().doc), 4);
        h.run_steps(2);
        assert!(
            nearest_stitch(&h, c.at) < 8.0,
            "the stitches are the square's"
        );
    }

    #[test]
    fn no_corner_widgets_on_text_curves_or_several_objects() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect id="sq" x="10" y="10" width="30" height="30" fill="#c00"/><circle id="dot" cx="70" cy="70" r="15" fill="#06c"/></svg>"##;
        let mut h = square();
        h.state_mut()
            .set_document(Document::from_svg(svg, "two", None).unwrap());
        h.run_steps(3);
        h.state_mut().set_selection(&[0]);
        h.run_steps(1);
        assert_eq!(widgets(&mut h).len(), 4);
        // A circle has no corners.
        h.state_mut().set_selection(&[1]);
        h.run_steps(1);
        assert!(widgets(&mut h).is_empty());
        // Two objects: the box's handles only.
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(1);
        assert!(widgets(&mut h).is_empty());
        // Text is text, however many corners its letters have.
        let spec = zigzag::document::TextSpec {
            text: "EH".into(),
            ..Default::default()
        };
        let t = h.state_mut().add_lettering(&spec, (0.0, 0.0)).unwrap();
        h.run_steps(3);
        assert_eq!(h.state().sel_index(), Some(t));
        let path = h.state_mut().editable_path().unwrap();
        assert!(!bezier::path_corners(&path).is_empty());
        assert!(h.state().corner_widgets().is_empty());
        // A locked shape isn't edited.
        h.state_mut().set_selection(&[0]);
        h.state_mut().doc.shapes[0].params.lock = Some(true);
        h.run_steps(1);
        assert!(widgets(&mut h).is_empty());
    }

    #[test]
    fn direct_selection_picks_a_corner_by_clicking_its_widget() {
        let mut h = square();
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let w = widgets(&mut h);
        let (c, at) = w[2];
        let on = screen(&h, at);
        click(&mut h, on);
        assert_eq!(h.state().path_edit.selected, vec![c.at_ref]);
        assert_eq!(widgets(&mut h).len(), 1, "its widget alone shows");
        pull(&mut h, w[2], 50.0);
        let after = h.state_mut().editable_path().unwrap();
        assert_eq!(after[0].anchors.len(), 5, "that corner alone");
        assert_eq!(h.state().undo.len(), 1);
        // The corner is still the one selected, as its two points now, so
        // its widget is still the one showing: drag it again for more.
        assert_eq!(h.state().path_edit.selected, vec![(0, 2), (0, 3)]);
        let w = widgets(&mut h);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].0.at_ref, c.at_ref);
        pull(&mut h, w[0], 20.0);
        let got = radii(&h, 0);
        assert!((got[2] - 70.0 / 2f64.sqrt()).abs() < 0.5, "{got:?}");
        assert_eq!(h.state().path_edit.selected.len(), 2);
    }

    fn flat(s: &zigzag::svg::Shape) -> Vec<P> {
        match &s.geometry {
            Geometry::Fill { rings, .. } => rings.concat(),
            Geometry::Stroke { lines, .. } => lines.iter().flat_map(|(l, _)| l.clone()).collect(),
        }
    }

    /// How far the points of `a` stray from the outline through `b`.
    fn stray(a: &[P], b: &[P]) -> f64 {
        let to_segment = |p: P, (u, v): (P, P)| {
            let d = v - u;
            let t = if d.dot(d) > 0.0 {
                ((p - u).dot(d) / d.dot(d)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.dist(u + d * t)
        };
        a.iter()
            .map(|&p| {
                (0..b.len())
                    .map(|k| to_segment(p, (b[k], b[(k + 1) % b.len()])))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max)
    }

    /// Round the corners of every object of a design that shows widgets,
    /// all together and one alone, then round them again: what the drag
    /// shows is what it leaves, the corners stay live (through a save and
    /// reopening too), the stitches are planned when it ends, it's one
    /// undo step, and undoing it gives the file back as it was. Returns
    /// how many objects had widgets.
    fn corners_hold_on(name: &str, svg: &str) -> usize {
        let mut h = square();
        h.state_mut()
            .set_document(Document::from_svg(svg, name, None).unwrap());
        h.run_steps(3);
        let mut rounded = 0;
        for i in 0..h.state().doc.shapes.len() {
            for alone in [false, true] {
                let s = h.state_mut();
                s.set_selection(&[i]);
                // Zoomed to the object, as someone working on it would be.
                let b = shape_bounds(&s.doc.shapes[i]);
                s.view.scale = (6000.0 / b.width().max(b.height()).max(1.0)) as f32;
                // (One rounded already starts from its sharp outline, as
                // the rest do.)
                if let Ok(live) = s.doc.live_corners(i)
                    && !live.is_plain()
                {
                    let sharp = LiveCorners::plain(live.base);
                    s.structural(|d| d.set_live_corners(i, &sharp)).unwrap();
                    s.undo.clear();
                    s.set_selection(&[i]);
                    s.replan();
                }
                let Some(path) = s.editable_path() else {
                    continue;
                };
                let w = s.corner_widgets();
                let Some(&(c, at)) = w.last() else {
                    continue;
                };
                let what = format!("{name}, object {i} ({}), alone: {alone}", s.names[i]);
                let before = s.doc.to_svg().unwrap();
                // (By uid: writing the path may spell the element's id anew.)
                let id = &s.doc.shapes[i].id;
                let uids: Vec<usize> = s
                    .doc
                    .shapes
                    .iter()
                    .filter(|x| x.id == *id)
                    .map(|x| x.uid)
                    .collect();
                let mine = |s: &Studio| -> Vec<Vec<P>> {
                    s.doc
                        .shapes
                        .iter()
                        .filter(|x| uids.contains(&x.uid))
                        .map(flat)
                        .collect()
                };
                let was = mine(s);
                let steps = s.undo.len();
                let corners = bezier::path_corners(&path).len();
                s.path_edit.selected = if alone { vec![c.at_ref] } else { vec![] };
                s.path_edit.picks_at = s.doc.rev();
                s.begin_corner_drag(path.clone(), c.at_ref, at);
                // A fifth of the way to as round as the corner can be.
                let reach = c.lu.min(c.lv) * 0.1 / c.radius_change((c.u + c.v).norm());
                s.update_point_drag(at + (c.u + c.v).norm() * reach, NO_MODS);
                let shown = mine(s);
                assert_ne!(shown, was, "{what}: the drag shows");
                assert_eq!(s.doc.to_svg().unwrap(), before, "{what}: the file waits");
                s.end_point_drag();
                assert!(!s.dirty, "{what}: stitches planned at the release");
                assert_eq!(s.undo.len(), steps + 1, "{what}: one undo step");
                let fresh = s.doc.plan_cached(&mut Default::default());
                assert_eq!(fresh.stitch_count(), s.design.stitch_count(), "{what}");
                // What was shown is what was left. (To within the 0.03 mm
                // that curves are flattened to: the file keeps three
                // decimals, and a curve read back from it may flatten to a
                // point more or less.)
                let left = mine(s);
                assert_eq!(shown.len(), left.len(), "{what}");
                for (a, b) in shown.iter().zip(&left) {
                    let d = stray(a, b).max(stray(b, a));
                    assert!(d < 0.5, "{what}: shown {d} from what's left");
                }
                // The corners are still live: as many widgets as before,
                // on the same uncut outline, also once saved and reopened.
                let j = s.sel_index().expect("still selected");
                let live = s.doc.live_corners(j).unwrap();
                let anchors = |p: &BezPath| p.iter().map(|sp| sp.anchors.len()).sum::<usize>();
                assert!(!live.is_plain(), "{what}: kept live");
                assert_eq!(anchors(&live.base), anchors(&path), "{what}");
                assert!(live.radius(c.at_ref) > 0.0, "{what}");
                let cut = live.radii.iter().flatten().filter(|r| **r > 0.0).count();
                assert_eq!(cut, if alone { 1 } else { corners }, "{what}");
                let saved = s.doc.to_svg().unwrap();
                let again = Document::from_svg(&saved, name, None).unwrap();
                let k = again
                    .shapes
                    .iter()
                    .position(|x| x.id == s.doc.shapes[j].id && x.part == s.doc.shapes[j].part)
                    .expect("there after reopening");
                let back = again.live_corners(k).unwrap();
                assert!(!back.is_plain(), "{what}: live after reopening");
                assert_eq!(anchors(&back.base), anchors(&path), "{what}");
                s.editable_path();
                assert_eq!(s.corner_widgets().len(), w.len(), "{what}: widgets stay");
                // Round it again, back to sharp: the outline it started as.
                let now = s.editable_path().unwrap();
                let (c2, at2) = *s
                    .corner_widgets()
                    .iter()
                    .find(|(x, _)| x.at_ref == c.at_ref)
                    .expect("its widget");
                s.begin_corner_drag(now, c2.at_ref, at2);
                s.update_point_drag(at2 - (c2.u + c2.v).norm() * (reach * 3.0), NO_MODS);
                s.end_point_drag();
                assert_eq!(s.undo.len(), steps + 2, "{what}: sharp again, a step");
                let j = s.sel_index().expect("still selected");
                let sharp = s.doc.live_corners(j).unwrap();
                assert!(sharp.is_plain(), "{what}: {:?}", sharp.radii);
                for (a, b) in mine(s).iter().zip(&was) {
                    let d = stray(a, b).max(stray(b, a));
                    assert!(d < 0.5, "{what}: sharp again {d} from where it began");
                }
                assert!(s.apply_history(crate::app::History::Undo));
                assert!(s.apply_history(crate::app::History::Undo));
                assert_eq!(s.doc.to_svg().unwrap(), before, "{what}: undone");
                assert_eq!(mine(s), was, "{what}: undone");
                s.undo.clear();
                s.redo.clear();
                rounded += 1;
            }
        }
        rounded / 2
    }

    #[test]
    fn corner_drags_hold_on_the_example_designs() {
        let mut rounded = 0;
        for name in ["badge", "groups", "lettering"] {
            let path = format!("{}/examples/{name}.svg", env!("CARGO_MANIFEST_DIR"));
            if let Ok(svg) = std::fs::read_to_string(&path) {
                rounded += corners_hold_on(name, &svg);
            }
        }
        assert!(rounded > 0, "no example had a corner to round");
    }

    /// The same of your own designs: every `.svg` in the folder
    /// `ZIGZAG_DESIGNS` names
    /// (`cargo test --features gui -- --ignored corner_drags_hold_on_designs_of_your_own`).
    #[test]
    #[ignore]
    fn corner_drags_hold_on_designs_of_your_own() {
        let dir = std::env::var("ZIGZAG_DESIGNS").expect("ZIGZAG_DESIGNS: a folder of .svg files");
        let (mut seen, mut rounded) = (0, 0);
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "svg") {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                let n = corners_hold_on(&name, &std::fs::read_to_string(&path).unwrap());
                eprintln!("{name}: {n} objects rounded");
                rounded += n;
                seen += 1;
            }
        }
        assert!(seen > 0, "no .svg files in {dir}");
        eprintln!("{seen} designs checked, {rounded} objects rounded");
    }

    #[test]
    fn round_corners_says_and_sets_what_the_handles_do() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        // Rounded by a handle: 3.5 mm (50 / √2 units).
        let w = widgets(&mut h);
        pull(&mut h, w[0], 50.0);
        let r = 50.0 / 2f64.sqrt();
        // The window opens on that radius, for those four corners.
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(3);
        let d = h.state().layout.corner_dialog.as_ref().unwrap();
        assert!((d.radius - r / 10.0).abs() < 0.006, "{}", d.radius);
        assert_eq!(d.cut, 4, "the rounded corners are corners to round");
        h.get_by_label("4 corners. Each rounds as far as its sides allow.");
        // OK with nothing changed: nothing to undo.
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().undo.len(), 1);
        // A radius typed there is the handles' radius from then on.
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(2);
        h.state_mut().layout.corner_dialog.as_mut().unwrap().radius = 6.0;
        h.run_steps(3);
        for got in radii(&h, 0) {
            assert!((got - 60.0).abs() < 0.05, "previewed: {got}");
        }
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().undo.len(), 2);
        for got in radii(&h, 0) {
            assert!((got - 60.0).abs() < 0.05, "{got}");
        }
        let w = widgets(&mut h);
        assert_eq!(w.len(), 4, "still live: the handles are there");
        // And a handle dragged from there is what the window says next.
        pull(&mut h, w[1], 20.0);
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(3);
        let d = h.state().layout.corner_dialog.as_ref().unwrap();
        let now = (60.0 + 20.0 / 2f64.sqrt()) / 10.0;
        assert!((d.radius - now).abs() < 0.02, "{} for {now}", d.radius);
        // Zero makes them sharp again: a plain square.
        h.state_mut().layout.corner_dialog.as_mut().unwrap().radius = 0.0;
        h.run_steps(3);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(radii(&h, 0), vec![0.0; 4]);
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 4);
        // A chamfer is cut into the path: ordinary points, no rounds.
        let w = widgets(&mut h);
        pull(&mut h, w[0], 50.0);
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(2);
        h.get_by_label("Chamfer").click();
        h.run_steps(3);
        h.get_by_label("OK").click();
        h.run_steps(3);
        let p = h.state().doc.edit_path(0).unwrap();
        assert_eq!(p[0].anchors.len(), 8);
        assert!(p[0].anchors.iter().all(|a| !a.has_handles()));
        assert!(h.state().doc.live_corners(0).unwrap().is_plain());
    }

    #[test]
    fn round_corners_previews_and_ok_keeps_it_as_one_step() {
        let mut h = square();
        h.state_mut().set_selection(&[0]);
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(3);
        // Previewed already.
        let p = h.state().doc.edit_path(0).unwrap();
        assert_eq!(p[0].anchors.len(), 8);
        assert!(h.state().undo.is_empty(), "nothing committed yet");
        // Modal: other edits wait (here Delete would remove the square).
        h.key_press(Key::Delete);
        h.run_steps(2);
        assert_eq!(h.state().doc.shapes.len(), 1, "Delete did nothing");
        // Chamfer instead, then OK.
        h.get_by_label("Chamfer").click();
        h.run_steps(3);
        let p = h.state().doc.edit_path(0).unwrap();
        assert!(
            p[0].anchors.iter().all(|a| !a.has_handles()),
            "straight cuts"
        );
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().layout.corner_dialog.is_none());
        assert_eq!(h.state().undo.len(), 1);
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 8);
        // Cancel puts it back.
        h.state_mut()
            .run_action(crate::commands::Action::RoundCorners);
        h.run_steps(3);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert_eq!(h.state().doc.edit_path(0).unwrap()[0].anchors.len(), 8);
        assert_eq!(h.state().undo.len(), 1);
    }

    #[test]
    fn the_anchor_point_tool_converts_points_and_moves_handles_alone() {
        let mut h = square();
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().set_selection(&[0]);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::C);
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::Anchor);
        assert!(h.state().doc.shapes[0].params.kind.is_some());
        let path = h.state_mut().editable_path().unwrap();
        let corner = path[0].anchors[0].p;
        // Drag from a corner: smooth handles, the leading one under the pointer.
        let pull = P::new(24.0, -12.0);
        let (from, to) = (screen(&h, corner), screen(&h, corner + pull));
        drag(&mut h, from, to);
        let p = h.state_mut().editable_path().unwrap();
        let a = p[0].anchors[0];
        assert!(a.is_smooth(), "{a:?}");
        assert!((a.h_out - (corner + pull)).len() < 1.0, "{a:?}");
        assert!((a.h_in - (corner - pull)).len() < 1.0);
        // Drag the out handle: it moves alone, the point stops being smooth.
        let (from, to) = (screen(&h, a.h_out), screen(&h, a.h_out + P::new(0.0, 60.0)));
        drag(&mut h, from, to);
        let b = h.state_mut().editable_path().unwrap()[0].anchors[0];
        assert!((b.h_in - a.h_in).len() < 1e-6, "the other handle stayed");
        assert!(!b.is_smooth());
        // Click the in handle's end: just that handle goes back in.
        let at = screen(&h, b.h_in);
        click(&mut h, at);
        let c = h.state_mut().editable_path().unwrap()[0].anchors[0];
        assert_eq!(c.h_in, c.p);
        assert_ne!(c.h_out, c.p);
        // Click the point: a corner.
        let at = screen(&h, c.p);
        click(&mut h, at);
        let d = h.state_mut().editable_path().unwrap()[0].anchors[0];
        assert!(!d.has_handles());
        // Drag a straight side: it bends.
        let p = h.state_mut().editable_path().unwrap();
        let mid = (p[0].anchors[1].p + p[0].anchors[2].p) * 0.5;
        let (from, to) = (screen(&h, mid), screen(&h, mid + P::new(40.0, 0.0)));
        drag(&mut h, from, to);
        let p2 = h.state_mut().editable_path().unwrap();
        let bent = bezier::cubic_at(&p2[0].cubic(1, 2), 0.5);
        assert!(bent.dist(mid + P::new(40.0, 0.0)) < 2.0, "{bent:?}");
        assert_eq!(h.state().undo.len(), 5, "each edit one undo step");
    }

    /// The square, selected and sewn as a fill whose rows follow a line
    /// of three points across it; and the line's points, where they are.
    fn lined_square() -> (Harness<'static, Studio>, Vec<P>) {
        let mut h = square();
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.state_mut().select_index(Some(0));
        h.run_steps(3);
        let b = shape_bounds(&h.state().doc.shapes[0]);
        let (c, w) = (b.center(), b.width());
        let at = [
            P::new(c.x - 0.3 * w, c.y),
            P::new(c.x, c.y - 0.2 * w),
            P::new(c.x + 0.3 * w, c.y),
        ];
        let line = SubPath {
            anchors: at.iter().map(|&p| bezier::Anchor::corner(p)).collect(),
            closed: false,
        };
        h.state_mut()
            .structural(|d| {
                d.shapes[0].params.kind = Some(Kind::Fill);
                set_fill_line(&mut d.shapes[0], Some(&line));
                Ok(())
            })
            .unwrap();
        h.run_steps(2);
        (h, at.to_vec())
    }

    fn line_of(h: &Harness<'_, Studio>) -> Vec<P> {
        zigzag::design::fill_line_path(&h.state().doc.shapes[0])
            .map_or(Vec::new(), |l| l.anchors.iter().map(|a| a.p).collect())
    }

    #[test]
    fn the_path_tools_edit_a_fills_direction_line_with_its_outline() {
        let (mut h, at) = lined_square();
        let outline = h.state().doc.edit_path(0).unwrap();
        let steps = h.state().undo.len();
        // Not with the Selection tool: the line is seen, not edited.
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 1);
        assert_eq!(h.state().path_edit.line, LineSlot::None);

        // Direct Selection: its points after the outline's, dragged as
        // they are. The outline stays as it's written.
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(p.len(), 2, "the outline, then the line");
        assert_eq!(h.state().path_edit.line, LineSlot::At(1));
        assert_eq!(p[1].anchors.len(), 3);
        let (from, to) = (screen(&h, at[1]), screen(&h, at[1] + P::new(0.0, -60.0)));
        drag(&mut h, from, to);
        let now = line_of(&h);
        assert!(now[1].dist(at[1] + P::new(0.0, -60.0)) < 2.0, "{:?}", now[1]);
        assert!(now[0].dist(at[0]) < 0.6 && now[2].dist(at[2]) < 0.6, "the others stay");
        assert_eq!(h.state().doc.edit_path(0).unwrap(), outline);
        assert_eq!(h.state().undo.len(), steps + 1, "one undo step");

        // An outline point dragged leaves the line where it is.
        let corner = outline[0].anchors[0].p;
        let (from, to) = (screen(&h, corner), screen(&h, corner + P::new(-30.0, -30.0)));
        drag(&mut h, from, to);
        assert_ne!(h.state().doc.edit_path(0).unwrap(), outline, "the outline moved");
        assert_eq!(line_of(&h), now);

        // Add Anchor Point on the line: a point more. The Anchor Point
        // tool pulls handles out of it; Delete Anchor Point takes points
        // away, until what's left is no line.
        h.state_mut().tool = Tool::AddAnchor;
        h.run_steps(2);
        let mid = now[0].lerp(now[1], 0.5);
        let on = screen(&h, mid);
        click(&mut h, on);
        let four = line_of(&h);
        assert_eq!(four.len(), 4);
        assert!(four[1].dist(mid) < 2.0);

        h.state_mut().tool = Tool::Anchor;
        h.run_steps(2);
        let (from, to) = (screen(&h, four[1]), screen(&h, four[1] + P::new(40.0, 0.0)));
        drag(&mut h, from, to);
        let g = h.state().doc.shapes[0].params.guide.clone().unwrap();
        assert!(g[1].h_out.0 > 2.0 && g[1].h_in.0 < -2.0, "smooth handles: {:?}", g[1]);
        assert_eq!(line_of(&h), four, "its points where they were");

        h.state_mut().tool = Tool::DeleteAnchor;
        h.run_steps(2);
        let on = screen(&h, line_of(&h)[1]);
        click(&mut h, on);
        assert_eq!(line_of(&h).len(), 3);
        // Undo brings the point back.
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(2);
        assert_eq!(line_of(&h).len(), 4);
    }

    #[test]
    fn the_line_is_out_of_the_way_while_points_of_the_outline_are_picked() {
        let (mut h, at) = lined_square();
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 2, "the outline, then the line");
        assert!(!h.state().path_edit.lines_away);
        // A click on a corner of the outline picks it: the outline is
        // what's edited now, and the line isn't there to catch.
        let outline = h.state().doc.edit_path(0).unwrap();
        let corner = screen(&h, outline[0].anchors[0].p);
        click(&mut h, corner);
        assert_eq!(h.state().path_edit.selected, vec![(0, 0)]);
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(p.len(), 1, "the outline alone");
        assert!(h.state().path_edit.lines_away);
        assert_eq!(h.state().path_edit.line, LineSlot::None);
        let rect = h.state().canvas_rect;
        let on_line = screen(&h, at[0].lerp(at[1], 0.5));
        assert!(!h.state().over_direction_line(rect, on_line), "nor the arrow drawn in its place");
        // Its points where they were: a click on one of them is a click
        // on the fill, which lets the corner go, and the line is back.
        let on_point = screen(&h, at[1]);
        click(&mut h, on_point);
        assert!(h.state().path_edit.selected.is_empty());
        assert_eq!(h.state().sel_index(), Some(0));
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 2);
        assert!(!h.state().path_edit.lines_away);
        assert!(line_of(&h).iter().zip(&at).all(|(a, b)| a.dist(*b) < 0.01), "nothing moved");
        // The other path tools pick no points: all of it stays in reach.
        click(&mut h, corner);
        assert!(h.state().path_edit.lines_away);
        h.state_mut().tool = Tool::AddAnchor;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 2);
    }

    #[test]
    fn a_direction_line_that_isnt_editable_is_drawn_and_the_pointer_goes_through_it() {
        use crate::commands::Action;
        let (mut h, at) = lined_square();
        let rect = h.state().canvas_rect;
        let on_line = screen(&h, at[0].lerp(at[1], 0.5));
        assert!(h.state().over_direction_line(rect, on_line));
        // View › Editable Stitch Direction off: the line is drawn, and
        // isn't the pointer's with the Selection tools.
        assert_eq!(h.state().action_checked(Action::ToggleEditDirection), Some(true));
        h.state_mut().run_action(Action::ToggleEditDirection);
        assert!(!h.state().prefs.edit_direction);
        h.run_steps(2);
        assert!(h.state().angle_indicator(rect, 0).is_some(), "drawn still");
        assert!(!h.state().over_direction_line(rect, on_line));
        // Nor a path tool's: Direct Selection has the outline alone, and
        // a drag from a point of the line moves no point of it.
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 1, "the outline alone");
        assert_eq!(h.state().path_edit.line, LineSlot::None);
        assert!(h.state().angle_indicator(rect, 0).is_some(), "drawn still");
        let shape = |h: &Harness<'_, Studio>| {
            let l = line_of(h);
            (l[1] - l[0], l[2] - l[1])
        };
        let was = shape(&h);
        let (from, to) = (screen(&h, at[1]), screen(&h, at[1] + P::new(0.0, 30.0)));
        drag(&mut h, from, to);
        let now = shape(&h);
        assert!(now.0.dist(was.0) < 0.01 && now.1.dist(was.1) < 0.01, "{now:?} from {was:?}");
        // The Fill Angle tool is for the line, and has it whatever the
        // switch says.
        h.state_mut().tool = Tool::Angle;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 1);
        assert!(h.state().path_edit.line_only);
        assert_ne!(h.state().path_edit.line, LineSlot::None);
        // On again, Direct Selection has it with the outline.
        h.state_mut().run_action(Action::ToggleEditDirection);
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 2);
    }

    /// The Shapes view is the shapes alone: no direction line across a
    /// selected fill, to see or to take hold of. The Fill Angle tool is
    /// for the line, and has it there too.
    #[test]
    fn the_shapes_view_shows_no_direction_line() {
        use crate::canvas::StitchView;
        let (mut h, at) = lined_square();
        let rect = h.state().canvas_rect;
        let on_line = screen(&h, at[0].lerp(at[1], 0.5));
        assert!(h.state().angle_indicator(rect, 0).is_some());
        assert!(h.state().over_direction_line(rect, on_line));
        h.state_mut().set_stitch_view(StitchView::Shapes);
        h.run_steps(2);
        assert!(h.state().shows_shapes());
        assert!(h.state().angle_indicator(rect, 0).is_none(), "not drawn");
        assert!(!h.state().over_direction_line(rect, on_line));
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 1, "the outline alone");
        assert_eq!(h.state().path_edit.line, LineSlot::None);
        assert!(h.state().angle_indicator(rect, 0).is_none(), "not drawn");
        h.state_mut().tool = Tool::Angle;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 1);
        assert!(h.state().path_edit.line_only);
        assert_ne!(h.state().path_edit.line, LineSlot::None);
        // Back among the stitches, it's back.
        h.state_mut().set_stitch_view(StitchView::Thread);
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        assert_eq!(h.state_mut().editable_path().unwrap().len(), 2);
        h.state_mut().tool = Tool::Select;
        h.run_steps(2);
        assert!(h.state().angle_indicator(rect, 0).is_some());
    }

    #[test]
    fn a_line_left_with_one_point_is_gone_and_its_fill_stays() {
        let (mut h, at) = lined_square();
        h.state_mut().tool = Tool::Direct;
        h.run_steps(2);
        h.state_mut().editable_path().unwrap();
        // Two of its three points picked, and deleted.
        h.state_mut().path_edit.selected = vec![(1, 0), (1, 1)];
        h.key_press(Key::Delete);
        h.run_steps(3);
        let _ = at;
        assert_eq!(h.state().doc.shapes[0].params.guide, None, "one point is no line");
        assert_eq!(h.state().doc.shapes.len(), 1, "the fill is still there");
        // (Direct Selection has the straight line of its angle to hold
        // instead, as the Fill Angle tool shows it.)
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(p.len(), 2, "its outline, and the straight line of its angle");
        assert_eq!(p[0].anchors.len(), 4);
        assert_eq!(p[1].anchors.len(), 3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(2);
        assert_eq!(line_of(&h).len(), 3, "undo brings the line back");
    }

    #[test]
    fn direct_selection_takes_hold_of_a_fills_straight_direction_line_by_its_points() {
        let mut h = square();
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.state_mut().select_index(Some(0));
        h.state_mut()
            .structural(|d| {
                d.shapes[0].params.kind = Some(Kind::Fill);
                d.shapes[0].params.angle = Some(0.0);
                Ok(())
            })
            .unwrap();
        h.state_mut().tool = Tool::Direct;
        h.run_steps(3);
        // The arrow drawn across the fill is a path of three points.
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(h.state().path_edit.line, LineSlot::At(1));
        let line: Vec<P> = p[1].anchors.iter().map(|a| a.p).collect();
        assert_eq!(line.len(), 3);
        let undo = h.state().undo.len();
        // A press on it between its points is on the fill, which moves.
        let was = shape_bounds(&h.state().doc.shapes[0]).center();
        let on = screen(&h, line[0].lerp(line[1], 0.5));
        drag(&mut h, on, on + Vec2::new(30.0, 0.0));
        let now = shape_bounds(&h.state().doc.shapes[0]).center();
        assert!(now.x > was.x + 1.0, "the fill moved: {was:?} to {now:?}");
        assert_eq!(h.state().doc.shapes[0].params.guide, None);
        assert_eq!(h.state().doc.shapes[0].params.fill_angle(), 0.0);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().undo.len(), undo);
        // An end dragged round turns the rows: still a straight line, so
        // an angle.
        let p = h.state_mut().editable_path().unwrap();
        let line: Vec<P> = p[1].anchors.iter().map(|a| a.p).collect();
        let half = line[2].dist(line[1]);
        let (from, to) = (screen(&h, line[2]), screen(&h, line[1] + P::new(half * 0.7, half * 0.7)));
        drag(&mut h, from, to);
        let s = &h.state().doc.shapes[0];
        assert_eq!(s.params.guide, None, "a straight line is an angle");
        let a = s.params.fill_angle().rem_euclid(180.0);
        assert!(a > 10.0 && a < 80.0, "turned: {a}");
        // Its middle pulled aside bends them: the fill has a line now.
        let p = h.state_mut().editable_path().unwrap();
        let line: Vec<P> = p[1].anchors.iter().map(|a| a.p).collect();
        let (from, to) = (screen(&h, line[1]), screen(&h, line[1]) + Vec2::new(40.0, -40.0));
        drag(&mut h, from, to);
        assert_eq!(line_of(&h).len(), 3, "a line of three points");
        assert_eq!(h.state().doc.shapes.len(), 1);
    }

    #[test]
    fn a_line_made_straight_is_an_angle() {
        let (mut h, at) = lined_square();
        h.state_mut().tool = Tool::DeleteAnchor;
        h.run_steps(2);
        let on = screen(&h, at[1]);
        click(&mut h, on);
        let s = &h.state().doc.shapes[0];
        assert_eq!(s.params.guide, None, "two points, nothing between them: straight");
        assert_eq!(s.params.angle, Some(0.0));
    }

    #[test]
    fn add_and_delete_anchor_point_tools() {
        let mut h = square();
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.run_steps(3);
        let before = shape_bounds(&h.state().doc.shapes[0]);
        // + (=) takes Add Anchor Point; a click on a side adds a point there.
        h.key_press(Key::Equals);
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::AddAnchor);
        assert_eq!(
            h.state().view_tools.pen_slot,
            Tool::AddAnchor,
            "the Pen slot shows it"
        );
        let p = h.state_mut().editable_path();
        assert!(p.is_none(), "nothing selected yet");
        let mid = P::new(before.center().x, before.min.y); // the middle of the top side
        let at = screen(&h, mid);
        click(&mut h, at);
        let p = h.state_mut().editable_path().unwrap();
        assert_eq!(
            p[0].anchors.len(),
            5,
            "the click picked the square up and added a point"
        );
        assert!(p[0].anchors.iter().any(|a| a.p.dist(mid) < 3.0));
        let after = shape_bounds(&h.state().doc.shapes[0]);
        assert!(
            (after.width() - before.width()).abs() < 0.5,
            "its shape unchanged"
        );
        // Option with Add Anchor Point deletes instead.
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        let at = screen(
            &h,
            p[0].anchors.iter().find(|a| a.p.dist(mid) < 3.0).unwrap().p,
        );
        click(&mut h, at);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
        assert_eq!(h.state_mut().editable_path().unwrap()[0].anchors.len(), 4);
        // - takes Delete Anchor Point; a click on a corner takes it out.
        h.key_press(Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::DeleteAnchor);
        let corner = h.state_mut().editable_path().unwrap()[0].anchors[0].p;
        let at = screen(&h, corner);
        click(&mut h, at);
        assert_eq!(h.state_mut().editable_path().unwrap()[0].anchors.len(), 3);
        assert_eq!(h.state().undo.len(), 3, "each one undo step");
    }

    #[test]
    fn the_pen_slot_has_illustrators_flyout() {
        let mut h = square();
        // Hold the Pen down: the flyout opens; let go on a tool to take it.
        let pen = h.get_by_label("Pen").rect().center();
        h.hover_at(pen);
        h.run_steps(1);
        h.drag_at(pen);
        h.run_steps(40);
        let item = h.get_by_label("Delete Anchor Point Tool").rect().center();
        h.hover_at(item);
        h.run_steps(1);
        h.drop_at(item);
        h.run_steps(3);
        assert_eq!(h.state().tool, Tool::DeleteAnchor);
        assert!(h.query_by_label("Pen Tool").is_none(), "closed");
        // The slot shows it now; Option-click steps to the next in the group.
        let slot = h.get_by_label("Delete Anchor Point").rect().center();
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.hover_at(slot);
        h.run_steps(1);
        h.drag_at(slot);
        h.run_steps(1);
        h.drop_at(slot);
        h.run_steps(2);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
        assert_eq!(h.state().tool, Tool::Anchor);
        // Right-click for the flyout; tear the group off into a toolbar.
        h.get_by_label("Anchor Point").click_secondary();
        h.run_steps(2);
        assert!(h.query_by_label("Add Anchor Point Tool").is_some());
        h.get_by_label("Tear Off").click();
        h.run_steps(3);
        assert!(
            h.query_by_label("Add Anchor Point Tool").is_none(),
            "the flyout closed"
        );
        assert!(
            h.query_by_label("Pen Tools").is_some(),
            "a toolbar of its own"
        );
        h.get_all_by_label("Add Anchor Point")
            .last()
            .expect("the toolbar's button")
            .click();
        h.run_steps(2);
        assert_eq!(h.state().tool, Tool::AddAnchor);
        h.get_by_label("Close Pen Tools").click();
        h.run_steps(2);
        assert!(h.query_by_label("Pen Tools").is_none());
    }

    #[test]
    fn dragging_plans_the_stitches_once_when_let_go() {
        let mut h = studio();
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.state_mut().set_tool(Tool::Direct);
        h.run_steps(2);
        let p = h.state_mut().editable_path().unwrap();
        let a = p[0].anchors[0].p;
        let from = screen(&h, a);
        let n = h.state().replans;
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=6 {
            h.hover_at(from + Vec2::new(4.0 * k as f32, 0.0));
            h.run_steps(1);
        }
        assert_eq!(
            h.state().replans,
            n,
            "nothing re-planned while dragging a point"
        );
        let preview = h.state_mut().editable_path().unwrap();
        assert!(preview[0].anchors[0].p.dist(a) > 1.0, "the outline follows");
        h.drop_at(from + Vec2::new(24.0, 0.0));
        h.run_steps(3);
        assert_eq!(h.state().replans, n + 1, "once on release");
        // Moving the object with the Selection tool: the same.
        h.state_mut().set_tool(Tool::Select);
        h.run_steps(2);
        let c = screen(&h, shape_bounds(&h.state().doc.shapes[i]).center());
        let n = h.state().replans;
        h.hover_at(c);
        h.run_steps(1);
        h.drag_at(c);
        h.run_steps(1);
        for k in 1..=6 {
            h.hover_at(c + Vec2::new(0.0, 5.0 * k as f32));
            h.run_steps(1);
        }
        assert_eq!(h.state().replans, n, "nothing re-planned while moving");
        h.drop_at(c + Vec2::new(0.0, 30.0));
        h.run_steps(3);
        assert_eq!(h.state().replans, n + 1);
    }

    #[test]
    fn direct_selection_on_an_unselected_paths_outline_edits_it_right_away() {
        let mut h = square();
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.run_steps(3);
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        let b = shape_bounds(&h.state().doc.shapes[0]);
        // Click the top side: the square, its two top points selected.
        let top = screen(&h, P::new(b.center().x, b.min.y));
        click(&mut h, top);
        assert_eq!(h.state().sel_index(), Some(0));
        let sel = h.state().path_edit.selected.clone();
        assert_eq!(sel.len(), 2, "{sel:?}");
        let p = h.state_mut().editable_path().unwrap();
        assert!(
            sel.iter()
                .all(|&(s, k)| (p[s].anchors[k].p.y - b.min.y).abs() < 1e-6)
        );
        // Unselected again: a drag on the side moves that side right away.
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        drag(&mut h, top, top + Vec2::new(0.0, -40.0));
        assert_eq!(h.state().sel_index(), Some(0));
        let after = shape_bounds(&h.state().doc.shapes[0]);
        assert!(after.min.y < b.min.y - 1.0, "the top side moved up");
        assert!((after.max.y - b.max.y).abs() < 1e-6, "the bottom stayed");
        // Inside (the fill): the whole object moves instead.
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        let before = shape_bounds(&h.state().doc.shapes[0]);
        let mid = screen(&h, before.center());
        drag(&mut h, mid, mid + Vec2::new(30.0, 0.0));
        let moved = shape_bounds(&h.state().doc.shapes[0]);
        assert!((moved.width() - before.width()).abs() < 1e-6);
        assert!(moved.min.x > before.min.x + 1.0);
    }

    /// The direction line and the connection of the object that was
    /// selected aren't the next one's: a point of another path dragged
    /// right away leaves that path its hole, and gives it no line.
    #[test]
    fn a_point_dragged_on_another_path_keeps_that_paths_hole() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect id="a" x="5" y="5" width="30" height="30" fill="#c00"/><path id="b" fill-rule="evenodd" d="M50 50L90 50L90 90L50 90Z M60 60L60 80L80 80L80 60Z" fill="#06c"/></svg>"##;
        let doc = Document::from_svg(svg, "two", None).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().set_document(doc);
        h.run_steps(3);
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.run_steps(3);
        let (a, b) = (0, 1);
        assert_eq!(h.state().names[..2], ["a", "b"]);
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[a]);
        h.run_steps(3);
        // (The selected fill's straight line is in its path, after its
        // outline: where the other path has its hole.)
        h.state_mut().editable_path();
        assert_eq!(h.state().path_edit.line, LineSlot::At(1));
        let rings = |h: &Harness<'_, Studio>| match &h.state().doc.shapes[1].geometry {
            Geometry::Fill { rings, .. } => rings.len(),
            _ => 0,
        };
        assert_eq!(rings(&h), 2);
        let was = shape_bounds(&h.state().doc.shapes[b]);
        let corner = screen(&h, was.max);
        drag(&mut h, corner, corner + Vec2::new(20.0, 20.0));
        assert_eq!(h.state().sel_index(), Some(b));
        assert_eq!(rings(&h), 2, "its hole is still a hole");
        assert!(h.state().doc.shapes[b].params.guide.is_none(), "and no line of its own");
        let now = shape_bounds(&h.state().doc.shapes[b]);
        assert!(now.max.x > was.max.x + 1.0 && now.max.y > was.max.y + 1.0, "the corner moved");
        assert!((now.min.x - was.min.x).abs() < 1e-6, "the rest stayed");
    }

    #[test]
    fn direct_selection_shift_picks_several_objects_and_a_drag_moves_them_together() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect id="a" x="10" y="10" width="20" height="20" fill="#c00"/><rect id="b" x="40" y="10" width="20" height="20" fill="#0a0"/><rect id="c" x="70" y="10" width="20" height="20" fill="#00c"/></svg>"##;
        let doc = Document::from_svg(svg, "three", None).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().set_document(doc);
        h.run_steps(3);
        h.state_mut().prefs.smart_guides = false;
        h.state_mut().request_fit();
        h.run_steps(3);
        h.state_mut().set_tool(Tool::Direct);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        let mid = |h: &Harness<'_, Studio>, i: usize| {
            screen(h, shape_bounds(&h.state().doc.shapes[i]).center())
        };
        let shift = |h: &mut Harness<'_, Studio>, on: bool| {
            let m = if on { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            h.event(egui::Event::ModifiersChanged(m));
            h.run_steps(1);
        };
        // A click picks one; Shift-click another picks it as well, the
        // first still the one whose points show.
        let at = mid(&h, 0);
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![0]);
        shift(&mut h, true);
        let at = mid(&h, 1);
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![0, 1]);
        assert_eq!(h.state().sel_index(), Some(0));
        // Shift-click it again lets go of it; and once more, back.
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![0]);
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![0, 1]);
        shift(&mut h, false);
        // A drag on either moves both, and not the third.
        let was: Vec<_> = (0..3).map(|i| shape_bounds(&h.state().doc.shapes[i])).collect();
        let at = mid(&h, 1);
        drag(&mut h, at, at + Vec2::new(0.0, 60.0));
        let now: Vec<_> = (0..3).map(|i| shape_bounds(&h.state().doc.shapes[i])).collect();
        let down = now[1].min.y - was[1].min.y;
        assert!(down > 1.0, "{down}");
        assert!((now[0].min.y - was[0].min.y - down).abs() < 1e-6, "both by the same");
        assert!((now[2].min.y - was[2].min.y).abs() < 1e-6, "the third stayed");
        assert_eq!(h.state().sel_indices(), vec![0, 1], "still both");
        assert_eq!(h.state().undo.len(), 1, "one step to undo");
        // Shift-drag one that isn't selected: it joins, and all three move.
        shift(&mut h, true);
        let at = mid(&h, 2);
        drag(&mut h, at, at + Vec2::new(0.0, 40.0));
        shift(&mut h, false);
        assert_eq!(h.state().sel_indices(), vec![0, 1, 2]);
        let then: Vec<_> = (0..3).map(|i| shape_bounds(&h.state().doc.shapes[i])).collect();
        let more = then[2].min.y - now[2].min.y;
        assert!(more > 1.0, "{more}");
        // (To what a file keeps of a coordinate.)
        assert!((then[0].min.y - now[0].min.y - more).abs() < 1e-3);
        assert!((then[1].min.y - now[1].min.y - more).abs() < 1e-3);
        // A plain click on one picks it alone again.
        let at = mid(&h, 2);
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![2]);
    }

    #[test]
    fn the_selection_tool_shows_the_selected_paths_points() {
        let mut h = square();
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        let uid = h.state().doc.shapes[0].uid;
        let rev = h.state().doc.rev();
        let cached = h.state().path_edit.outlines.get(&uid).cloned();
        assert!(
            cached.is_some_and(|(r, p)| r == rev && p.is_some_and(|p| p[0].anchors.len() == 4)),
            "its outline read once and kept for drawing its points"
        );
    }

    #[test]
    fn the_pointer_over_a_point_is_told_without_the_whole_hit_test() {
        // What shows the pointer is over a point (`over_point`) is the
        // start of what a press there finds (`direct_hit`): they agree
        // everywhere, whatever is picked and so whichever handles show.
        let mut h = studio();
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.state_mut().set_tool(Tool::Direct);
        h.run_steps(2);
        let path = h.state_mut().editable_path().expect("the sun's outline");
        let every: Vec<AnchorRef> = (0..path[0].anchors.len()).map(|k| (0, k)).collect();
        let tol = 6.0 / h.state().view.scale as f64;
        // Round every point and handle end, closer than the reach and
        // further, and across the whole of the shape between them.
        let mut b = zigzag::geom::Bounds::empty();
        let mut at = Vec::new();
        for a in &path[0].anchors {
            for p in [a.p, a.h_in, a.h_out] {
                b.add(p);
                for (dx, dy) in (-4..=4).flat_map(|x| (-4..=4).map(move |y| (x, y))) {
                    at.push(p + P::new(dx as f64, dy as f64) * (tol * 0.45));
                }
            }
        }
        for (gx, gy) in (0..=60).flat_map(|x| (0..=60).map(move |y| (x, y))) {
            at.push(P::new(
                b.min.x + (b.max.x - b.min.x) * gx as f64 / 60.0,
                b.min.y + (b.max.y - b.min.y) * gy as f64 / 60.0,
            ));
        }
        for picked in [vec![], vec![(0, 0)], every] {
            h.state_mut().path_edit.selected = picked.clone();
            let s = h.state();
            let (mut over, mut handles) = (0, 0);
            for &q in &at {
                let hit = s.direct_hit(Some(&path), q, tol);
                let want = matches!(hit, Hit::Anchor(_) | Hit::Handle(..) | Hit::Corner(_));
                assert_eq!(s.over_point(Some(&path), q, tol), want, "{q:?}, {picked:?} picked");
                over += want as usize;
                handles += matches!(hit, Hit::Handle(..)) as usize;
                assert!(!s.over_point(None, q, tol));
            }
            assert!(over > 0 && over < at.len(), "{over} of {}, {picked:?} picked", at.len());
            assert_eq!(handles > 0, !picked.is_empty(), "{picked:?} picked");
        }
    }

    #[test]
    fn a_dragged_points_neighbours_are_gathered_once() {
        // The points a dragged one snaps to are the path's others: found
        // at the drag's first move and kept, and the point still lands on
        // one of them.
        let mut h = studio();
        let i = sun(&h);
        h.state_mut().set_selection(&[i]);
        h.state_mut().set_tool(Tool::Direct);
        h.run_steps(2);
        let path = h.state_mut().editable_path().expect("the sun's outline");
        let n: usize = path.iter().map(|sp| sp.anchors.len()).sum();
        let (a, to) = (path[0].anchors[0].p, path[0].anchors[1].p);
        let (from, near) = (screen(&h, a), screen(&h, to) + Vec2::new(3.0, 2.0));
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        let mut seen: Option<Rc<[P]>> = None;
        for k in 1..=4 {
            h.hover_at(from + (near - from) * (k as f32 / 4.0));
            h.run_steps(1);
            let others = h.state().path_edit.drag.as_ref().and_then(|d| d.others.clone());
            let others = others.expect("gathered by the first move");
            assert_eq!(others.len(), n - 1);
            assert!(!others.contains(&a) && others.contains(&to));
            if let Some(was) = &seen {
                assert!(Rc::ptr_eq(was, &others), "not gathered again");
            }
            seen = Some(others);
        }
        h.drop_at(near);
        h.run_steps(3);
        let now = h.state().doc.edit_path(i).unwrap();
        assert!(now[0].anchors[0].p.dist(to) < 1e-6, "snapped onto its neighbour: {:?}", now[0].anchors[0].p);
    }
}
