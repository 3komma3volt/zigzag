//! The Shapes view (the status bar, and View › Shapes): each object as a
//! flat shape in its thread color, for designing. It's drawn from the
//! document, not from the plan, so an edit shows in the frame it's made,
//! however long its stitches take; and they're planned once editing
//! pauses (see `planner::PAUSE`), not for every step of a drag.
//!
//! A photo is its picture, over its frame as it's sewn there (the plain
//! shape until the picture's read: see `reference_images`).
//!
//! An object's area is cut into triangles once (and again only when its
//! geometry changes), and made a mesh at the zoom it's shown at. Panning
//! moves the mesh, and a gesture draws it through its transform, as the
//! painter's stitches are (see `canvas::draw_design_cached`).

use crate::app::Studio;
use crate::canvas::{self, MeshEntry, StitchView, View};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use std::collections::HashMap;
use zigzag::boolean;
use zigzag::geom::{Affine, Bounds, P, Polyline};
use zigzag::params::Kind;
use zigzag::photo::Placed;
use zigzag::svg::{Geometry, Shape};

/// How wide a line of thread is drawn, mm (as the Thread view's).
const THREAD_MM: f32 = 0.4;

/// What an object is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// The area it's filled in.
    Area,
    /// Satin along a line, or round an edge: the area its columns cover.
    Columns,
    /// A line of thread along its lines, or round its edge.
    Line,
}

/// What `s` is drawn as; none if it isn't sewn.
fn look(s: &Shape) -> Option<Look> {
    let kind = s.params.kind.unwrap_or(Kind::Fill);
    if s.params.hidden() || kind == Kind::Skip {
        return None;
    }
    Some(match (&s.geometry, kind) {
        (Geometry::Stroke { .. }, Kind::Satin) => Look::Columns,
        (Geometry::Fill { .. }, Kind::Satin) if s.params.is_border() => Look::Columns,
        (Geometry::Stroke { .. }, _) => Look::Line,
        // Couching set to Fill covers the area with yarn.
        (Geometry::Fill { .. }, Kind::Couching) if s.params.couching_fills() => Look::Area,
        (Geometry::Fill { .. }, Kind::Run | Kind::Blanket | Kind::Couching | Kind::Manual) => Look::Line,
        (Geometry::Fill { .. }, _) => Look::Area,
    })
}

/// The picture `s` is drawn as: a photo's, sewn as one.
pub(crate) fn pictured(s: &Shape) -> Option<&zigzag::document::references::ReferenceSource> {
    let sewn = s.params.kind == Some(Kind::Photo) && look(s) == Some(Look::Area);
    s.photo.as_ref().filter(|p| sewn && p.embedded_raster)
}

/// What an object's drawing is made from, hashed: every point (a multiply
/// and a turn each), so it's right whatever changed it, every frame.
fn key(s: &Shape, look: Look) -> u64 {
    let mut h: u64 = look as u64 + 1;
    let mut eat = |v: u64| h = (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    let line = |eat: &mut dyn FnMut(u64), l: &[P]| {
        eat(l.len() as u64);
        for p in l {
            eat(p.x.to_bits());
            eat(p.y.to_bits());
        }
    };
    match &s.geometry {
        Geometry::Fill { rings, rule } => {
            eat(*rule as u64);
            rings.iter().for_each(|r| line(&mut eat, r));
        }
        Geometry::Stroke { lines, width } => {
            eat(width.to_bits() ^ 1);
            for (l, closed) in lines {
                eat(*closed as u64);
                line(&mut eat, l);
            }
        }
    }
    if look == Look::Columns {
        eat(s.params.width.map_or(0, f64::to_bits));
        eat(s.outline as u64);
        // (How two lines are paired into a column, hashed directly without allocating.)
        match s.params.satin_rails() {
            None => eat(0),
            Some((r, swap)) => {
                eat(1);
                eat(r as u64);
                eat(swap as u64);
            }
        }
    }
    h
}

/// An object's drawing, in design units.
struct Outline {
    /// Its area's triangles, three corners each.
    triangles: Vec<P>,
    /// Its edges (which soften the triangles'), or its lines of thread;
    /// whether each is closed.
    lines: Vec<(Polyline, bool)>,
    bounds: Bounds,
}

impl Outline {
    fn of(s: &Shape, look: Look) -> Outline {
        let mut triangles = Vec::new();
        let lines: Vec<(Polyline, bool)> = match (look, &s.geometry) {
            (Look::Line, Geometry::Stroke { lines, .. }) => lines.clone(),
            (Look::Line, Geometry::Fill { rings, .. }) => {
                rings.iter().map(|r| (r.clone(), true)).collect()
            }
            _ => {
                let (rings, rule) = match &s.geometry {
                    Geometry::Fill { rings, rule } if look == Look::Area => (rings.clone(), *rule),
                    _ => zigzag::design::coverage(s)
                        .unwrap_or((Vec::new(), zigzag::geom::FillRule::NonZero)),
                };
                let parts = boolean::parts(&rings, rule);
                parts.iter().for_each(|p| triangulate(p, &mut triangles));
                parts.into_iter().flatten().map(|r| (r, true)).collect()
            }
        };
        let mut bounds = Bounds::empty();
        lines.iter().flat_map(|(l, _)| l).for_each(|&p| bounds.add(p));
        Outline { triangles, lines, bounds }
    }

    /// The mesh that draws its area as a picture lying over it so.
    fn pictured(&self, rect: Rect, view: &View, texture: egui::TextureId, at: Placed) -> egui::Mesh {
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.vertices.extend(self.triangles.iter().map(|&p| {
            let (u, v) = at.within(p);
            egui::epaint::Vertex {
                pos: view.to_screen(rect, p),
                uv: Pos2::new(u as f32, v as f32),
                color: Color32::WHITE,
            }
        }));
        mesh.indices.extend(0..self.triangles.len() as u32);
        mesh
    }

    /// The mesh that draws it at this zoom.
    fn mesh(&self, ctx: &egui::Context, rect: Rect, view: &View, color: Color32) -> egui::Mesh {
        let mut mesh = egui::Mesh::default();
        mesh.vertices.extend(self.triangles.iter().map(|&p| egui::epaint::Vertex {
            pos: view.to_screen(rect, p),
            uv: egui::epaint::WHITE_UV,
            color,
        }));
        mesh.indices.extend(0..self.triangles.len() as u32);
        let width = if self.triangles.is_empty() { (THREAD_MM * view.scale).max(1.0) } else { 1.0 };
        let stroke = Stroke::new(width, color);
        // (Points too near the last to tell apart on screen are passed
        // over: zoomed out, most of a traced outline's.)
        let ppp = ctx.pixels_per_point();
        let near = 0.4 / ppp;
        let lines = self.lines.iter().filter_map(|(l, closed)| {
            let mut pts: Vec<Pos2> = Vec::with_capacity(l.len());
            for (k, &p) in l.iter().enumerate() {
                let q = view.to_screen(rect, p);
                let last = k + 1 == l.len() && !closed;
                if pts.last().is_none_or(|&a| a.distance(q) > near) || last {
                    pts.push(q);
                }
            }
            (pts.len() > 1).then(|| match *closed && pts.len() > 2 {
                true => zigzag::editor::overlay::loop_line(pts, stroke),
                false => egui::Shape::line(pts, stroke),
            })
        });
        mesh.append(canvas::tessellate(ctx, ppp, lines.collect()));
        mesh
    }
}

/// Cut a part (its outline and holes, as [`boolean::parts`] gives them)
/// into triangles, three corners each, added to `out`. By trapezoids: the
/// part is crossed level by level, from corner to corner, and what's
/// between the same two edges from one level to the next is one piece.
fn triangulate(rings: &[Polyline], out: &mut Vec<P>) {
    // Each edge from its upper end to its lower (level ones bound nothing).
    let mut edges: Vec<(P, P)> = Vec::new();
    for r in rings {
        for (k, &a) in r.iter().enumerate() {
            let b = r[(k + 1) % r.len()];
            if a.y < b.y {
                edges.push((a, b));
            } else if b.y < a.y {
                edges.push((b, a));
            }
        }
    }
    edges.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut levels: Vec<f64> = edges.iter().flat_map(|e| [e.0.y, e.1.y]).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    let x_at = |e: usize, y: f64| {
        let (a, b) = edges[e];
        if y <= a.y {
            a.x
        } else if y >= b.y {
            b.x
        } else {
            a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y))
        }
    };
    let mut piece = |l: usize, r: usize, top: f64, bottom: f64| {
        let c = [(l, top), (r, top), (r, bottom), (l, bottom)].map(|(e, y)| P::new(x_at(e, y), y));
        if c[0] != c[1] {
            out.extend([c[0], c[1], c[2]]);
        }
        if c[2] != c[3] {
            out.extend([c[0], c[2], c[3]]);
        }
    };
    // The edges crossing this level, left to right, and the piece open
    // right of each: the edge on its other side, and where it began.
    let (mut across, mut next) = (Vec::<usize>::new(), 0);
    let mut open: Vec<Option<(usize, f64)>> = vec![None; edges.len()];
    let mut opened: Vec<usize> = Vec::new();
    for w in levels.windows(2) {
        let (top, bottom) = (w[0], w[1]);
        across.retain(|&e| edges[e].1.y > top);
        while next < edges.len() && edges[next].0.y <= top {
            across.push(next);
            next += 1;
        }
        let mid = (top + bottom) / 2.0;
        across.sort_by(|&a, &b| x_at(a, mid).total_cmp(&x_at(b, mid)));
        let was = std::mem::take(&mut opened);
        let mut now: Vec<(usize, (usize, f64))> = Vec::with_capacity(across.len() / 2);
        for pair in across.chunks_exact(2) {
            let began = match open[pair[0]] {
                Some((r, at)) if r == pair[1] => {
                    open[pair[0]] = None;
                    at
                }
                _ => top,
            };
            now.push((pair[0], (pair[1], began)));
        }
        // (What didn't go on ends here.)
        for l in was {
            if let Some((r, at)) = open[l].take() {
                piece(l, r, at, top);
            }
        }
        for (l, o) in now {
            open[l] = Some(o);
            opened.push(l);
        }
    }
    let end = levels.last().copied().unwrap_or(0.0);
    for l in opened {
        if let Some((r, at)) = open[l].take() {
            piece(l, r, at, end);
        }
    }
}

struct Drawn {
    key: u64,
    /// The frame it was last drawn in: what isn't drawn is let go.
    used: u64,
    outline: Outline,
    /// The mesh, and what it was made for: the zoom and the color.
    mesh: Option<(u64, MeshEntry)>,
}

/// The objects' drawings, kept between frames by their uids.
#[derive(Default)]
pub struct ShapeMeshes {
    kept: HashMap<usize, Drawn>,
    frame: u64,
    /// How many drawings, and meshes, have been made.
    #[cfg(test)]
    made: (usize, usize),
}

impl ShapeMeshes {
    /// Draw `s`, through each of `through`: as `picture` (its texture, and
    /// how wide it is to its height), if it's a photo whose picture is read.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        view: &View,
        s: &Shape,
        look: Look,
        picture: Option<(egui::TextureId, f64)>,
        through: &[Option<Affine>],
    ) {
        let ctx = painter.ctx();
        let frame = self.frame;
        let key = key(s, look);
        let d = {
            let same = self.kept.get(&s.uid).is_some_and(|d| d.key == key);
            if same {
                let d = self.kept.get_mut(&s.uid).unwrap();
                d.used = frame;
                d
            } else {
                #[cfg(test)]
                {
                    self.made.0 += 1;
                }
                self.kept.insert(
                    s.uid,
                    Drawn {
                        key,
                        used: frame,
                        outline: Outline::of(s, look),
                        mesh: None,
                    },
                );
                self.kept.get_mut(&s.uid).unwrap()
            }
        };
        let b = &d.outline.bounds;
        let on_screen = || {
            let pad = THREAD_MM * view.scale + 2.0;
            Rect::from_two_pos(view.to_screen(rect, b.min), view.to_screen(rect, b.max))
                .expand(pad)
                .intersects(painter.clip_rect())
        };
        if !b.is_empty() && (through.iter().any(Option::is_some) || on_screen()) {
            let color = canvas::color32(s.color);
            let [r, g, bl] = s.color.map(u64::from);
            let style = (u64::from(view.scale.to_bits()) << 32
                | u64::from(ctx.pixels_per_point().to_bits()))
                ^ (r << 16 | g << 8 | bl).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            // (Its picture, once it's read, in place of the plain shape.)
            let style = match picture {
                Some((texture, _)) => {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (style, texture).hash(&mut h);
                    h.finish()
                }
                None => style,
            };
            let origin = view.to_screen(rect, P::default());
            if d.mesh.as_ref().is_none_or(|(k, _)| *k != style) {
                #[cfg(test)]
                {
                    self.made.1 += 1;
                }
                let placed = picture.and_then(|(texture, wide)| match &s.geometry {
                    Geometry::Fill { rings, .. } => Some((texture, Placed::over(rings, 1.0 / wide)?)),
                    Geometry::Stroke { .. } => None,
                });
                let mesh = match placed {
                    Some((texture, at)) => d.outline.pictured(rect, view, texture, at),
                    None => d.outline.mesh(ctx, rect, view, color),
                };
                d.mesh = Some((style, MeshEntry::new(style, origin, mesh)));
            }
            if let Some((_, entry)) = &mut d.mesh {
                for m in through {
                    match m {
                        Some(m) => entry.paint_through(painter, origin, rect, view, *m),
                        None => entry.paint(painter, origin),
                    }
                }
            }
        }
    }
}

impl Studio {
    /// The canvas shows shapes: that's the view, and the stitch-out isn't
    /// part way through (it's of stitches: it shows them, and the shapes
    /// are back at its end).
    pub(crate) fn shows_shapes(&self) -> bool {
        self.ws.view_tools.stitch_view == StitchView::Shapes && self.player.is_none() && !self.playing
    }

    /// The view the canvas is in now.
    pub(crate) fn view_shown(&self) -> StitchView {
        match self.ws.view_tools.stitch_view {
            StitchView::Shapes if !self.shows_shapes() => StitchView::Thread,
            v => v,
        }
    }

    /// Change the view. Shapes leaves a stitch-out that's part way through.
    pub(crate) fn set_stitch_view(&mut self, v: StitchView) {
        let now = self.ws.view_tools.stitch_view;
        if v == StitchView::Lines && now != v {
            self.ws.view_tools.before_lines = now;
        }
        if v == StitchView::Shapes {
            self.playing = false;
            self.player = None;
        }
        self.ws.view_tools.stitch_view = v;
    }

    /// Nothing on show needs the stitches as they are now: an edit's can
    /// wait for a pause.
    pub(crate) fn stitches_can_wait(&self) -> bool {
        let v = &self.ws.view_tools;
        self.shows_shapes()
            && !(v.density || v.points || v.order_labels || self.machine.open)
            // (Simplify Design counts the stitches of what it previews.)
            && self.layout.design_dialog.is_none()
            && self.mcp_waiting.is_none()
            // (The first plan there is isn't held: until it's in, there
            // are no stitches to play or count.)
            && !self.ed.design.blocks.is_empty()
    }

    /// Draw the document's shapes, the bottom layer first.
    pub(crate) fn draw_shapes(&self, painter: &egui::Painter, rect: Rect) {
        let mut meshes = self.shape_meshes.borrow_mut();
        meshes.frame = meshes.frame.wrapping_add(1);
        let frame = meshes.frame;
        let hidden = self.hidden_text();
        let drag = self.ws.drag.as_ref().filter(|d| d.base.shapes.len() == self.ed.doc.shapes.len());
        let mut carried = vec![false; self.ed.doc.shapes.len()];
        for &i in drag.iter().flat_map(|d| &d.carried) {
            if let Some(slot) = carried.get_mut(i) {
                *slot = true;
            }
        }
        for (i, s) in self.ed.doc.shapes.iter().enumerate() {
            let Some(look) = look(s).filter(|_| hidden != Some(i)) else {
                continue;
            };
            // What a gesture carries, as it was when it began, through the
            // gesture's transform (and where it was, for a copy). A line
            // of thread stays as wide as it is, whatever size it's made:
            // resized or turned, it's drawn as it is now.
            let m = drag.filter(|_| carried[i]).map(|d| (d, d.m));
            let picture = pictured(s).and_then(|p| self.images.ready(&p.source));
            match m {
                Some((d, m)) if look != Look::Line || m[..4] == [1.0, 0.0, 0.0, 1.0] => {
                    let all = [None, Some(m)];
                    let through = if d.copy { &all[..] } else { &all[1..] };
                    meshes.draw(painter, rect, &self.ws.view, &d.base.shapes[i], look, picture, through);
                }
                _ => meshes.draw(painter, rect, &self.ws.view, s, look, picture, &[None]),
            }
        }
        meshes.kept.retain(|_, d| d.used == frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::PAUSE;
    use eframe::egui::{Key, Vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use zigzag::geom::FillRule;

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
        <path id="frame" d="M5 5H55V55H5Z M15 15V45H45V15Z" fill="#c00000" fill-rule="evenodd"/>
        <rect id="box" x="60" y="10" width="20" height="20" fill="#00a000"/>
        <path id="line" d="M60 40H90" fill="none" stroke="#0000c0" stroke-width="0.4"/>
        <path id="band fill=satin" d="M60 50H90" fill="none" stroke="#c0c000" stroke-width="4"/>
    </svg>"##;

    fn studio() -> Harness<'static, Studio> {
        let mut s = Studio::with_file(None, None);
        s.set_document(zigzag::document::Document::from_svg(SVG, "t", None).unwrap());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 900.0))
            .with_step_dt(0.02)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(4);
        h
    }

    fn shapes(h: &mut Harness<'static, Studio>) {
        h.state_mut().set_stitch_view(StitchView::Shapes);
        h.run_steps(3);
    }

    fn area(t: &[P]) -> f64 {
        t.chunks_exact(3)
            .map(|t| zigzag::geom::cross(t[1] - t[0], t[2] - t[0]).abs() / 2.0)
            .sum()
    }

    /// The triangles cover what the rings do, once: their areas add up to
    /// it, and points all over are in one when they're inside, and none
    /// when they aren't.
    fn covers(rings: &[Polyline], rule: FillRule) {
        let parts = boolean::parts(rings, rule);
        let mut t = Vec::new();
        parts.iter().for_each(|p| triangulate(p, &mut t));
        let want: f64 = parts
            .iter()
            .map(|p| {
                let a: Vec<f64> = p.iter().map(|r| boolean::ring_area(r).abs()).collect();
                a[0] - a[1..].iter().sum::<f64>()
            })
            .sum();
        assert!((area(&t) - want).abs() < want * 1e-6 + 1e-6, "{} {want}", area(&t));
        let mut b = Bounds::empty();
        rings.iter().flatten().for_each(|&p| b.add(p));
        let flat: Vec<Polyline> = parts.into_iter().flatten().collect();
        // (None on its edge, as the first would be.)
        for k in 1..400 {
            let (u, v) = (k as f64 * 0.618_034 % 1.0, k as f64 * 0.414_214 % 1.0);
            let p = P::new(b.min.x + b.width() * u, b.min.y + b.height() * v);
            let inside = zigzag::geom::point_inside(&flat, FillRule::EvenOdd, p);
            let n = t
                .chunks_exact(3)
                .filter(|t| {
                    let s = [0, 1, 2].map(|i| {
                        let (a, b) = (t[i], t[(i + 1) % 3]);
                        zigzag::geom::cross(b - a, p - a) > 0.0
                    });
                    s[0] == s[1] && s[1] == s[2] && area(t) > 0.0
                })
                .count();
            assert_eq!(n, inside as usize, "{p:?}");
        }
    }

    #[test]
    fn triangles_cover_a_shape_once_and_leave_its_holes_open() {
        let at = |pts: &[(f64, f64)]| -> Polyline { pts.iter().map(|&(x, y)| P::new(x, y)).collect() };
        let round = |cx: f64, cy: f64, r: f64, n: usize| -> Polyline {
            (0..n)
                .map(|k| {
                    let a = k as f64 * std::f64::consts::TAU / n as f64;
                    P::new(cx + r * a.cos(), cy + r * a.sin())
                })
                .collect()
        };
        // A frame; a disc with two holes, one with an island in it; a star
        // that crosses itself, by either rule; a comb; two apart.
        let frame = [
            at(&[(0.0, 0.0), (90.0, 0.0), (90.0, 90.0), (0.0, 90.0)]),
            at(&[(20.0, 20.0), (20.0, 70.0), (70.0, 70.0), (70.0, 20.0)]),
        ];
        covers(&frame, FillRule::EvenOdd);
        covers(
            &[
                round(0.0, 0.0, 100.0, 200),
                round(-40.0, 3.0, 30.0, 57),
                round(45.0, -7.0, 35.0, 80),
                round(45.0, -7.0, 12.0, 11),
            ],
            FillRule::EvenOdd,
        );
        let star: Polyline = (0..5).map(|k| round(50.0, 50.0, 50.0, 5)[k * 2 % 5]).collect();
        covers(std::slice::from_ref(&star), FillRule::NonZero);
        covers(std::slice::from_ref(&star), FillRule::EvenOdd);
        let mut comb = vec![P::new(0.0, 50.0)];
        for k in 0..40 {
            let x = k as f64 * 5.0;
            comb.extend([P::new(x, (k % 7) as f64), P::new(x + 3.0, (k % 5) as f64), P::new(x + 4.0, 40.0)]);
        }
        comb.push(P::new(200.0, 50.0));
        covers(&[comb], FillRule::NonZero);
        covers(&[round(0.0, 0.0, 9.0, 9), round(40.0, 4.0, 9.0, 31)], FillRule::NonZero);
        // Nothing, and no area: nothing drawn.
        let mut t = Vec::new();
        triangulate(&[], &mut t);
        triangulate(&[at(&[(0.0, 0.0), (9.0, 0.0), (4.0, 0.0)])], &mut t);
        assert!(t.is_empty());
    }

    /// A hair-thin tip, or a line that turns back on itself, is drawn
    /// where it is: nothing reaches past the object's own edge.
    #[test]
    fn a_sharp_corner_draws_no_spike() {
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0));
        let view = View { scale: 4.0, ..View::default() };
        let at = |pts: &[(f64, f64)]| -> Polyline { pts.iter().map(|&(x, y)| P::new(x, y)).collect() };
        for ring in [
            // A sliver; a tongue out of a square; the same, with no width;
            // and a tip that ends on a side a fraction of a unit long.
            at(&[(0.0, 0.0), (300.0, 0.5), (0.0, 1.0)]),
            at(&[(0.0, 0.0), (90.0, 0.0), (90.0, 45.0), (200.0, 45.3), (90.0, 45.4), (90.0, 90.0), (0.0, 90.0)]),
            at(&[(0.0, 0.0), (90.0, 0.0), (90.0, 45.0), (200.0, 45.0), (90.0, 45.0), (90.0, 90.0), (0.0, 90.0)]),
            at(&[(0.0, 0.0), (90.0, 0.0), (90.0, 45.0), (200.0, 45.0), (200.0, 45.2), (90.0, 45.4), (0.0, 90.0)]),
        ] {
            for k in 0..ring.len() {
                let mut ring = ring.clone();
                ring.rotate_left(k);
                for triangles in [Vec::new(), vec![ring[0]; 3]] {
                    let mut bounds = Bounds::empty();
                    ring.iter().for_each(|&p| bounds.add(p));
                    let o = Outline { triangles, lines: vec![(ring.clone(), true)], bounds };
                    let mesh = o.mesh(&ctx, rect, &view, Color32::RED);
                    let room = Rect::from_two_pos(view.to_screen(rect, bounds.min), view.to_screen(rect, bounds.max))
                        .expand(THREAD_MM * view.scale * 2.0 + 4.0);
                    for v in &mesh.vertices {
                        assert!(room.contains(v.pos), "{:?} out of {room:?}", v.pos);
                    }
                }
            }
        }
    }

    #[test]
    fn objects_are_drawn_as_they_sew() {
        let mut h = studio();
        let find = |h: &Harness<'static, Studio>, id: &str| {
            h.state().ed.doc.shapes.iter().position(|s| s.id.starts_with(id)).unwrap()
        };
        let (frame, line, band) = (find(&h, "frame"), find(&h, "line"), find(&h, "band"));
        let d = &mut h.state_mut().ed.doc.shapes;
        d[band].params.kind = Some(Kind::Satin);
        assert_eq!(look(&d[frame]), Some(Look::Area));
        assert_eq!(look(&d[line]), Some(Look::Line));
        assert_eq!(look(&d[band]), Some(Look::Columns));
        // The hole's open; satin along a line is as wide as it sews.
        let a = Outline::of(&d[frame], Look::Area);
        assert!((area(&a.triangles) - 1600.0 * 100.0).abs() < 100.0, "{}", area(&a.triangles));
        let a = Outline::of(&d[band], Look::Columns);
        assert!((a.bounds.height() - 40.0).abs() < 0.5, "{:?}", a.bounds);
        let was = key(&d[band], Look::Columns);
        d[band].params.width = Some(2.0);
        assert_ne!(key(&d[band], Look::Columns), was);
        assert!((Outline::of(&d[band], Look::Columns).bounds.height() - 20.0).abs() < 0.5);
        d[frame].params.kind = Some(Kind::Run);
        assert_eq!(look(&d[frame]), Some(Look::Line), "a run round its edges");
        d[frame].params.kind = Some(Kind::Couching);
        assert_eq!(look(&d[frame]), Some(Look::Line), "couching round its edges");
        d[frame].params.border = Some(false);
        assert_eq!(look(&d[frame]), Some(Look::Area), "couching that fills it");
        d[frame].params.border = None;
        d[frame].params.kind = Some(Kind::Skip);
        assert_eq!(look(&d[frame]), None, "not stitched");
        d[line].params.hide = Some(true);
        assert_eq!(look(&d[line]), None, "hidden");
    }

    /// A photo is shown as its picture, lying over its frame as it's sewn
    /// there: the plain shape only until the picture's read.
    #[test]
    fn a_photo_is_shown_as_its_picture_over_its_frame() {
        use base64::Engine;
        let mut h = studio();
        let png = vectorcraft_trace::Raster::from_fn(60, 40, |x, _| {
            let v = if x < 30 { 20 } else { 235 };
            [v, v, v, 255]
        })
        .encode_png();
        let picture = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let said = zigzag::photo::FlashOptions::default().params();
        let photo = h.state_mut().ed.doc.add_photo(picture.into(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        let uid = h.state().ed.doc.shapes[photo].uid;
        let texture = |h: &Harness<'static, Studio>| {
            h.state().shape_meshes.borrow().kept[&uid].mesh.as_ref().map(|(_, m)| m.texture())
        };
        shapes(&mut h);
        let source = h.state().ed.doc.shapes[photo].photo.clone().unwrap().source;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.state().images.ready(&source).is_none() {
            assert!(std::time::Instant::now() < until, "the picture wasn't read");
            std::thread::sleep(std::time::Duration::from_millis(2));
            h.run_steps(1);
        }
        h.run_steps(2);
        let (read, wide) = h.state().images.ready(&source).unwrap();
        assert_eq!(wide, 1.5);
        assert_eq!(texture(&h), Some(read));
        // Each corner of its frame is that corner of the picture, however
        // it's been turned or flipped since.
        let corners = |h: &Harness<'static, Studio>| {
            let s = &h.state().ed.doc.shapes[photo];
            let Geometry::Fill { rings, .. } = &s.geometry else { panic!() };
            let ring = rings[0].clone();
            let at = Placed::over(rings, 1.0 / wide).unwrap();
            let view = h.state().ws.view;
            let rect = h.state().ws.canvas_rect;
            let mesh = Outline::of(s, Look::Area).pictured(rect, &view, read, at);
            assert_eq!(mesh.texture_id, read);
            assert_eq!(mesh.vertices.len(), 6, "its two triangles");
            let found: Vec<(f32, f32)> = ring
                .iter()
                .map(|&c| {
                    let q = view.to_screen(rect, c);
                    let v = mesh.vertices.iter().find(|v| v.pos.distance(q) < 0.01).expect("a corner");
                    // (To a thousandth of the picture.)
                    ((v.uv.x * 1e3).round() / 1e3 + 0.0, (v.uv.y * 1e3).round() / 1e3 + 0.0)
                })
                .collect();
            (ring, found)
        };
        let (was, uv) = corners(&h);
        assert_eq!(uv, vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        let c = crate::app::shape_bounds(&h.state().ed.doc.shapes[photo]).center();
        h.state_mut().set_selection(&[photo]);
        h.state_mut().transform_selected(zigzag::geom::rotate_about(c, 90.0), "Rotated");
        h.run_steps(2);
        let (now, uv) = corners(&h);
        assert!(now[0].dist(was[0]) > 100.0, "turned");
        assert_eq!(uv, vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        assert_eq!(texture(&h), Some(read), "the same picture, not read again");
        // Sewn as something else, it's that: a plain shape in its thread.
        h.state_mut().ed.doc.shapes[photo].params.kind = Some(Kind::Fill);
        h.run_steps(2);
        assert_eq!(texture(&h), Some(egui::TextureId::default()));
        h.state_mut().ed.doc.shapes[photo].params.kind = Some(Kind::Photo);
        h.run_steps(2);
        assert_eq!(texture(&h), Some(read));
        // An outline that's another shape: the picture upright over all of
        // it, at its own proportions, and only what's inside it shown.
        let at = |pts: &[(f64, f64)]| -> Polyline { pts.iter().map(|&(x, y)| P::new(x, y)).collect() };
        let odd = [at(&[(0.0, 0.0), (300.0, 0.0), (150.0, 400.0)])];
        let over = Placed::over(&odd, 1.0 / wide).unwrap();
        assert!(!over.whole);
        assert_eq!((over.top, over.left), (P::new(600.0, 0.0), P::new(0.0, 400.0)));
        assert_eq!(over.within(P::new(150.0, 200.0)), (0.5, 0.5));
        for p in &odd[0] {
            let (u, v) = over.within(*p);
            assert!((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v), "{u} {v}");
        }
    }

    #[test]
    fn drawings_are_kept_until_they_change() {
        let mut h = studio();
        shapes(&mut h);
        let n = h.state().ed.doc.shapes.len();
        let made = |h: &Harness<'static, Studio>| h.state().shape_meshes.borrow().made;
        assert_eq!(made(&h), (n, n));
        // Still, and panned: nothing's made again.
        h.state_mut().ws.view.center.x += 30.0;
        h.run_steps(3);
        assert_eq!(made(&h), (n, n));
        // Another color, or another zoom: the mesh alone.
        h.state_mut().ed.doc.shapes[0].color = [1, 2, 3];
        h.run_steps(2);
        assert_eq!(made(&h), (n, n + 1));
        h.state_mut().ws.view.scale *= 1.01;
        h.run_steps(2);
        assert_eq!(made(&h), (n, 2 * n + 1));
        // Dragged: drawn through the gesture, so not at all.
        let i = h.state().ed.doc.shapes.iter().position(|s| s.id == "box").unwrap();
        h.state_mut().set_selection(&[i]);
        h.run_steps(2);
        let rect = h.state().ws.canvas_rect;
        // (Not from its very middle: a point of its fill's direction
        // line is there, and a drag from that bends the line.)
        let at = h.state().ws.view.to_screen(
            rect,
            crate::app::shape_bounds(&h.state().ed.doc.shapes[i]).center(),
        ) + egui::Vec2::new(0.0, 14.0);
        let (before, stitches) = (made(&h), h.state().ed.replans);
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        for k in 1..10 {
            h.hover_at(at + Vec2::new(k as f32 * 4.0, 0.0));
            h.run_steps(1);
        }
        assert!(h.state().ws.drag.is_some());
        assert_eq!(made(&h), before);
        assert_eq!(h.state().ed.replans, stitches, "the plan's left alone");
        // Let go: its new outline, in that frame.
        h.drop_at(at + Vec2::new(36.0, 0.0));
        h.run_steps(3);
        assert_eq!(made(&h).0, before.0 + 1);
        // Gone from the document: gone from here.
        h.key_press(Key::Delete);
        h.run_steps(3);
        assert_eq!(h.state().shape_meshes.borrow().kept.len(), n - 1);
    }

    /// Change the first object's spacing, as a slider's step would.
    fn edit(h: &mut Harness<'static, Studio>, spacing: f64) {
        h.state_mut().ed.doc.shapes[0].params.spacing = Some(spacing);
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
    }

    #[test]
    fn stitches_wait_for_a_pause_in_editing() {
        let mut h = studio();
        shapes(&mut h);
        let was = h.state().ed.replans;
        // (A fiftieth of a second a frame.)
        let pause = (PAUSE / 0.02) as usize;
        for k in 0..4 {
            edit(&mut h, 0.5 + k as f64 * 0.1);
            h.run_steps(pause / 2);
            assert_eq!(h.state().ed.replans, was, "still editing");
            assert!(!h.state().plan_is_current(), "and it's known");
            assert!(h.query_by_label_contains("Updating stitches").is_some());
        }
        h.run_steps(pause);
        assert_eq!(h.state().ed.replans, was + 1, "planned once");
        assert!(h.state().plan_is_current());
        let fresh = h.state().ed.doc.plan_cached(&mut Default::default());
        assert_eq!(h.state().ed.design.stitch_count(), fresh.stitch_count());
        // In the other views, at once.
        h.state_mut().set_stitch_view(StitchView::Thread);
        edit(&mut h, 0.5);
        assert!(h.state().plan_is_current());
    }

    #[test]
    fn what_needs_the_stitches_doesnt_wait() {
        // An export (it plans for itself), another view, the density map,
        // another tab and back, the stitch-out, and a step through it.
        type Act = fn(&mut Studio);
        let acts: [(&str, Act); 6] = [
            ("export", |s| s.plan_now()),
            ("view", |s| s.set_stitch_view(StitchView::Lines)),
            ("density", |s| s.ws.view_tools.density = true),
            ("play", |s| s.toggle_play()),
            ("step", |s| s.jump_stop(false)),
            ("worker", |s| {
                s.ed.planner.slow = true;
                s.hurry_plan();
            }),
        ];
        for (what, act) in acts {
            let mut h = studio();
            shapes(&mut h);
            edit(&mut h, 0.9);
            assert!(h.state().ed.planner.pending, "{what}: held");
            act(h.state_mut());
            h.run_steps(1);
            if what == "worker" {
                for _ in 0..300 {
                    if h.state().plan_is_current() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    h.run_steps(1);
                }
            }
            assert!(h.state().plan_is_current(), "{what}");
            let fresh = h.state().ed.doc.plan_cached(&mut Default::default());
            assert_eq!(h.state().ed.design.stitch_count(), fresh.stitch_count(), "{what}");
        }
    }

    #[test]
    fn another_tab_keeps_an_edit_whose_stitches_were_waiting() {
        let mut h = studio();
        shapes(&mut h);
        edit(&mut h, 0.9);
        assert!(h.state().ed.planner.pending);
        h.state_mut().run_action(crate::commands::Action::New);
        h.run_steps(3);
        h.state_mut().run_action(crate::commands::Action::PreviousTab);
        h.run_steps((PAUSE / 0.02) as usize + 5);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes[0].params.spacing, Some(0.9));
        assert!(s.plan_is_current());
        let fresh = s.ed.doc.plan_cached(&mut Default::default());
        assert_eq!(s.ed.design.stitch_count(), fresh.stitch_count());
    }

    #[test]
    fn the_status_bar_has_room_for_the_views() {
        let mut s = Studio::with_file(None, None);
        s.set_document(zigzag::document::Document::from_svg(SVG, "t", None).unwrap());
        let mut h = Harness::builder()
            .with_size(crate::ui_scale::MIN_WINDOW)
            .with_step_dt(0.02)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(4);
        shapes(&mut h);
        for waiting in [false, true] {
            if waiting {
                edit(&mut h, 0.9);
            }
            let views = h.get_by_label("Stitch Lines").rect();
            let stats = h.get_by_label_contains("mm · ").rect();
            assert!(views.right() <= stats.left(), "{views:?} {stats:?}");
            let time = h.query_all_by_label_contains(" min").count();
            assert_eq!(time, 0, "what there's no room for is left out");
        }
    }

    #[test]
    fn a_stitch_out_shows_thread_and_shapes_come_back() {
        let mut h = studio();
        h.get_by_label("Shapes").click();
        h.run_steps(3);
        assert!(h.state().shows_shapes());
        h.state_mut().toggle_play();
        h.run_steps(2);
        assert!(!h.state().shows_shapes());
        assert_eq!(h.state().view_shown(), StitchView::Thread, "lit in the status bar");
        // Paused part way, it's still the stitches; at the end, shapes.
        h.state_mut().toggle_play();
        h.run_steps(2);
        assert!(h.state().player.is_some() && !h.state().shows_shapes());
        h.state_mut().speed = 1e6;
        h.state_mut().toggle_play();
        h.run_steps(5);
        assert!(h.state().player.is_none() && h.state().shows_shapes());
        // Shapes, chosen part way, leaves it.
        h.state_mut().player = Some(5);
        h.run_steps(2);
        h.get_by_label("Shapes").click();
        h.run_steps(3);
        assert!(h.state().shows_shapes() && h.state().player.is_none());
        // ⌘Y and back.
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Y);
        h.run_steps(2);
        assert_eq!(h.state().view_shown(), StitchView::Lines);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Y);
        h.run_steps(2);
        assert_eq!(h.state().view_shown(), StitchView::Shapes);
    }
}
