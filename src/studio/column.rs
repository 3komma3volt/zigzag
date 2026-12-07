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

use crate::app::{Studio, Tool};
use crate::cursors::Glyph;
use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke};
use zigzag::bezier;
use zigzag::geom::P;
use zigzag::i18n::tr;

const BLUE: Color32 = Color32::from_rgb(40, 140, 255);
/// How near a press has to be to a point to be on it, and how far a press
/// on one has to move to drag it (screen points).
const REACH: f32 = 5.0;
const DRAG: f32 = 3.0;

/// Whose clicks the tool takes: Wilcom's (a click is a corner point, a
/// right-click a curve point) where Wilcom and Hatch run, or Embrilliance's
/// (a click is a curve point, a click with Alt or Control a corner, a
/// right-click ends the column) on a Mac and an iPad.
pub(crate) fn corner_first() -> bool {
    #[cfg(test)]
    if let Some(wilcom) = tests::CLICKS.with(|c| c.get()) {
        return wilcom;
    }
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
    grab: Option<(usize, Pos2, bool)>,
    /// The press still down placed the last point.
    placed: bool,
}

impl ColumnDraw {
    /// Take back what the press still down did: the point it placed, or
    /// its hold on one.
    pub(crate) fn call_off(&mut self) {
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

impl Studio {
    /// Canvas input and drawing for the Satin Column tool.
    pub fn column_canvas(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        painter: &egui::Painter,
        rect: Rect,
    ) {
        self.snap_targets(None, false);
        let wilcom = corner_first();
        let (pressed, down, alt, shift, press_pos, pos) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                // The other kind of point: Alt and, as in Embrilliance,
                // Control. (Not Wilcom's Control, which is something else.)
                i.modifiers.alt || (!wilcom && i.modifiers.ctrl),
                // Shift: the new point square to its partner or straight
                // on down its edge, in 45° steps (as with the Pen).
                i.modifiers.shift,
                i.pointer.press_origin(),
                i.pointer.interact_pos(),
            )
        });
        // What a click places, and what one with Alt held does.
        let corner = wilcom != alt;
        let view = self.view;
        let to = |p: P| view.to_screen(rect, p);
        let on = |pts: &[(P, bool)], at: Pos2| {
            pts.iter()
                .position(|&(p, _)| (to(p) - at).length() <= REACH)
        };
        let hover = pos.filter(|_| resp.hovered());
        let over = hover.and_then(|at| on(&self.view_tools.column.pts, at));

        // ---- Press. (Not while Space pans the view.)
        let panning = !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_down(Key::Space));
        if pressed
            && resp.hovered()
            && !panning
            && let Some(at) = press_pos.or(pos)
        {
            match on(&self.view_tools.column.pts, at) {
                Some(i) => {
                    let d = &mut self.view_tools.column;
                    if alt {
                        d.pts[i].1 = !d.pts[i].1;
                    } else {
                        d.grab = Some((i, at, false));
                    }
                }
                None => {
                    self.column_place(rect, at, corner, shift);
                    self.view_tools.column.placed = true;
                }
            }
        }
        // ---- A right-click. Wilcom's: a curve point, or the point under
        // it a curve. Embrilliance's: the column ends. (A click, not a
        // press: a drag with that button moves the view.)
        if resp.secondary_clicked()
            && !panning
            && let Some(at) = pos
        {
            if !wilcom {
                self.finish_column();
            } else if let Some(i) = on(&self.view_tools.column.pts, at) {
                self.view_tools.column.pts[i].1 = false;
            } else {
                self.column_place(rect, at, false, shift);
            }
        }
        // ---- A point being dragged: its edge follows.
        if down
            && let Some((i, from, moved)) = self.view_tools.column.grab
            && let Some(at) = pos
            && (moved || (at - from).length() >= DRAG)
        {
            let others: Vec<P> = self
                .view_tools
                .column
                .pts
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, p)| p.0)
                .collect();
            let q = self.snap_point(self.view.to_design(rect, at), None, false, &others);
            let d = &mut self.view_tools.column;
            d.grab = Some((i, from, true));
            if let Some(p) = d.pts.get_mut(i) {
                p.0 = q;
            }
            ui.ctx().request_repaint();
        }
        if !down {
            self.view_tools.column.grab = None;
            self.view_tools.column.placed = false;
        }
        // ---- Double-click a point: a corner, or smooth again.
        if resp.double_clicked()
            && !alt
            && let Some(i) = pos.and_then(|at| on(&self.view_tools.column.pts, at))
        {
            let d = &mut self.view_tools.column;
            d.pts[i].1 = !d.pts[i].1;
        }

        // ---- The ladder so far; while nothing's held, on to the pointer
        // (as the next click would make it, snapped as click placement does).
        let preview_pt = if !self.view_tools.column.pts.is_empty()
            && !down
            && over.is_none()
            && let Some(at) = hover
        {
            let raw = self.view.to_design(rect, at);
            let own: Vec<P> = self.view_tools.column.pts.iter().map(|p| p.0).collect();
            let from = column_from(&self.view_tools.column.pts);
            Some(self.snap_point(raw, from, shift, &own))
        } else {
            None
        };
        let d = &self.view_tools.column;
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
                painter.add(egui::Shape::line(line, Stroke::new(1.0, BLUE)));
            }
        }
        // Its rungs: the stitch at each pair. (And half of one, from a
        // point to where its partner would go.)
        let rung = Stroke::new(1.0, BLUE.gamma_multiply(0.6));
        for pair in shown.chunks_exact(2) {
            painter.line_segment([to(pair[0].0), to(pair[1].0)], rung);
        }
        for (k, &(p, corner)) in d.pts.iter().enumerate() {
            let c = to(p);
            let fill = if k + 1 == d.pts.len() { BLUE } else { Color32::WHITE };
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
            _ => "=",
        }));
        self.hud(
            painter,
            rect,
            match (d.pts.len(), wilcom) {
                (0, true) => tr("Click one edge of the column, then the other: each pair is a stitch across it · click for a corner, right-click for a curve"),
                (0, false) => tr("Click one edge of the column, then the other: each pair is a stitch across it"),
                (n, _) if n % 2 == 1 => tr("Click the other edge: the stitch here lies from point to point · Shift: square across, or 45° steps"),
                (_, true) => tr("Click the next pair, further along (click: a corner, right-click: a curve, Shift: 45° steps) · drag a point to move it · Backspace takes the last one back · Enter ends the column"),
                (_, false) => tr("Click the next pair, further along (Alt-click: a corner, Shift: 45° steps) · drag a point to move it · Backspace takes the last one back · Enter ends the column"),
            },
        );
    }

    /// Whether a right-click on the canvas is the tool's just now, and
    /// not the canvas's menu: Wilcom's curve point, or the end of a column
    /// begun with Embrilliance's clicks.
    pub(crate) fn column_right_click(&self) -> bool {
        self.tool == Tool::Column && (corner_first() || !self.view_tools.column.pts.is_empty())
    }

    /// A new point of the column at `at` on screen, snapped: a corner in
    /// its edge, or a curve point.
    fn column_place(&mut self, rect: Rect, at: Pos2, corner: bool, shift: bool) {
        let raw = self.view.to_design(rect, at);
        let own: Vec<P> = self.view_tools.column.pts.iter().map(|p| p.0).collect();
        let from = column_from(&self.view_tools.column.pts);
        let q = self.snap_point(raw, from, shift, &own);
        let d = &mut self.view_tools.column;
        d.pts.push((q, corner));
        d.untwist();
    }

    /// Enter and Escape end the column being drawn, keeping it; Backspace
    /// takes back its last point.
    pub fn column_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.tool != Tool::Column
            || ctx.egui_wants_keyboard_input()
            || self.view_tools.column.pts.is_empty()
        {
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
        if end {
            self.finish_column();
        }
        if back {
            let d = &mut self.view_tools.column;
            d.pts.pop();
            d.grab = None;
            d.placed = false;
        }
        end || back
    }

    /// End the column being drawn: a new satin object, or nothing (and a
    /// word why) if there's too little of it.
    pub fn finish_column(&mut self) {
        let d = &mut self.view_tools.column;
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
        let color = self.new_shape_color();
        let mut idx = 0;
        match self.structural(|d| {
            idx = d.add_column(&pairs, color)?;
            Ok(())
        }) {
            Ok(()) => {
                self.set_selection(&[idx]);
                self.status = zigzag::trn!(
                    "Drew a satin column with {n} rung.",
                    "Drew a satin column with {n} rungs.",
                    n = n
                );
            }
            Err(e) => self.status = zigzag::tr!("Couldn't add the column: {error}", error = format!("{e:#}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Vec2;
    use egui_kittest::Harness;
    use zigzag::params::Kind;

    thread_local! {
        /// Whose clicks a test is of ([`corner_first`]), whatever it runs on.
        pub(super) static CLICKS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// The tool in hand, with Wilcom's clicks or Embrilliance's.
    fn studio_with(wilcom: bool) -> Harness<'static, Studio> {
        CLICKS.with(|c| c.set(Some(wilcom)));
        studio()
    }

    fn studio() -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::P);
        h.run_steps(1);
        assert_eq!(h.state().tool, Tool::Column);
        assert_eq!(h.state().view_tools.pen_slot, Tool::Column);
        h
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(2);
        // (Apart: two clicks are not a double-click.)
        h.run_steps(30);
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
        h.run_steps(31);
    }

    /// Three pairs across a column that runs left to right, 40 points wide.
    fn ladder(h: &Harness<'_, Studio>) -> [[Pos2; 2]; 3] {
        let c = h.state().canvas_rect.center();
        [-150.0, 0.0, 150.0].map(|x| [c + Vec2::new(x, -20.0), c + Vec2::new(x + 15.0, 20.0)])
    }

    #[test]
    fn pairs_of_clicks_draw_a_satin_column_with_a_stitch_along_each() {
        let mut h = studio();
        let at = ladder(&h);
        for pair in at {
            for p in pair {
                click(&mut h, p);
            }
        }
        assert_eq!(h.state().view_tools.column.pts.len(), 6);
        assert!(h.state().doc.shapes.is_empty(), "the tool's, until it's ended");
        h.key_press(Key::Enter);
        h.run_steps(3);
        let s = h.state();
        assert!(s.view_tools.column.pts.is_empty());
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.undo.len(), 1, "one step");
        assert_eq!(s.sel_indices(), vec![0]);
        let shape = &s.doc.shapes[0];
        assert_eq!(shape.params.kind, Some(Kind::Satin));
        assert_eq!(shape.params.rails, Some((1, 2)));
        // Two rails through the points clicked, and the middle pair's rung.
        let path = s.doc.edit_path(0).unwrap();
        assert_eq!(path.len(), 3);
        for (k, rail) in path[..2].iter().enumerate() {
            for (a, pair) in rail.anchors.iter().zip(&at) {
                let on = s.view.to_screen(s.canvas_rect, a.p);
                assert!((on - pair[k]).length() < 1.0, "rail {k}");
            }
        }
        // It sews, as one column, each stitch about as long as it's wide
        // and leaning as the pairs do.
        let info = s.satin_info_shown(0).expect("a satin with rails to show");
        assert_eq!(info.rails.len(), 1);
        assert!(s.design.stitch_count() > 30, "{} stitches", s.design.stitch_count());
        assert!(s.status.contains('3'), "{}", s.status);
    }

    #[test]
    fn shift_squares_a_point_to_its_partner_or_on_down_its_edge() {
        let mut h = studio();
        let c = h.state().canvas_rect.center();
        let shift = |h: &mut Harness<'_, Studio>, at: Pos2| {
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
            h.run_steps(1);
            click(h, at);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
        };
        click(&mut h, c + Vec2::new(-150.0, -20.0));
        // Across the column: straight down from its partner.
        shift(&mut h, c + Vec2::new(-138.0, 20.0));
        // On down the edge: level with the point before it.
        shift(&mut h, c + Vec2::new(0.0, -31.0));
        let pts: Vec<P> = h.state().view_tools.column.pts.iter().map(|p| p.0).collect();
        assert_eq!(pts.len(), 3);
        assert!((pts[1].x - pts[0].x).abs() < 1e-6, "square across: {pts:?}");
        assert!((pts[2].y - pts[0].y).abs() < 1e-6, "level down the edge: {pts:?}");
    }

    #[test]
    fn a_pair_clicked_the_other_way_round_is_untwisted() {
        let mut h = studio();
        let at = ladder(&h);
        click(&mut h, at[0][0]);
        click(&mut h, at[0][1]);
        // The far edge first.
        click(&mut h, at[1][1]);
        click(&mut h, at[1][0]);
        let s = h.state();
        let pts: Vec<Pos2> = s
            .view_tools
            .column
            .pts
            .iter()
            .map(|p| s.view.to_screen(s.canvas_rect, p.0))
            .collect();
        assert!((pts[2] - at[1][0]).length() < 1.0 && (pts[3] - at[1][1]).length() < 1.0);
    }

    #[test]
    fn backspace_takes_a_point_back_and_too_little_draws_nothing() {
        let mut h = studio();
        let at = ladder(&h);
        for p in [at[0][0], at[0][1], at[1][0]] {
            click(&mut h, p);
        }
        h.key_press(Key::Backspace);
        h.run_steps(2);
        assert_eq!(h.state().view_tools.column.pts.len(), 2);
        // One pair isn't a column.
        h.key_press(Key::Enter);
        h.run_steps(2);
        assert!(h.state().doc.shapes.is_empty());
        assert!(h.state().view_tools.column.pts.is_empty());
        assert!(h.state().undo.is_empty());
        // Two pairs and a point over: the point is left out. Another tool
        // ends it too.
        for p in [at[0][0], at[0][1], at[1][0], at[1][1], at[2][0]] {
            click(&mut h, p);
        }
        h.key_press(Key::V);
        h.run_steps(3);
        let s = h.state();
        assert_eq!(s.tool, Tool::Select);
        assert_eq!(s.doc.shapes.len(), 1);
        assert_eq!(s.doc.edit_path(0).unwrap().len(), 2, "two rails, no rung between two pairs");
    }

    #[test]
    fn wilcoms_clicks_a_click_is_a_corner_and_a_right_click_a_curve() {
        let mut h = studio_with(true);
        let at = ladder(&h);
        // One edge in corners, the other in curves.
        for pair in at {
            click(&mut h, pair[0]);
            right_click(&mut h, pair[1]);
        }
        let s = h.state();
        let corners: Vec<bool> = s.view_tools.column.pts.iter().map(|p| p.1).collect();
        assert_eq!(corners, [true, false, true, false, true, false]);
        assert!(!egui::Popup::is_any_open(&h.ctx), "a point, not the canvas's menu");
        assert!(s.doc.shapes.is_empty());
        // A right-click on a corner: a curve point. Again: still one.
        for _ in 0..2 {
            right_click(&mut h, at[1][0]);
            assert!(!h.state().view_tools.column.pts[2].1);
        }
        assert_eq!(h.state().view_tools.column.pts.len(), 6);
        // Alt-click it: a corner again. An Alt-click off the points is a
        // curve point, for a mouse with one button.
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.run_steps(1);
        click(&mut h, at[1][0]);
        assert!(h.state().view_tools.column.pts[2].1);
        let further = at[2].map(|p| p + Vec2::new(120.0, 0.0));
        click(&mut h, further[0]);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
        click(&mut h, further[1]);
        let kinds: Vec<bool> = h.state().view_tools.column.pts[6..].iter().map(|p| p.1).collect();
        assert_eq!(kinds, [false, true]);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let path = h.state().doc.edit_path(0).unwrap();
        assert!(!path[0].anchors[1].has_handles(), "a corner");
        assert!(path[1].anchors[1].is_smooth(), "the other edge curves");
        // With another tool the right button is the canvas's menu again.
        h.key_press(Key::V);
        h.run_steps(3);
        right_click(&mut h, at[0][0] + Vec2::new(0.0, -200.0));
        assert!(egui::Popup::is_any_open(&h.ctx));
    }

    #[test]
    fn embrilliances_clicks_a_click_is_a_curve_and_a_right_click_ends_the_column() {
        let mut h = studio_with(false);
        let at = ladder(&h);
        // One edge in curves; the other in corners, with Alt and with
        // Control.
        for (pair, held) in at.into_iter().zip([egui::Modifiers::ALT, egui::Modifiers::CTRL, egui::Modifiers::ALT]) {
            click(&mut h, pair[0]);
            h.event(egui::Event::ModifiersChanged(held));
            h.run_steps(1);
            click(&mut h, pair[1]);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
        }
        let corners: Vec<bool> = h.state().view_tools.column.pts.iter().map(|p| p.1).collect();
        assert_eq!(corners, [false, true, false, true, false, true]);
        // A right-click ends it, wherever it is: no point there, no menu.
        right_click(&mut h, at[2][0] + Vec2::new(100.0, 0.0));
        let s = h.state();
        assert!(s.view_tools.column.pts.is_empty());
        assert_eq!(s.doc.shapes.len(), 1);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        let path = s.doc.edit_path(0).unwrap();
        assert_eq!(path[0].anchors.len(), 3);
        assert!(path[0].anchors[1].is_smooth(), "a curve");
        assert!(!path[1].anchors[1].has_handles(), "the other edge's corner");
        // With no column begun, the right button is the canvas's menu.
        right_click(&mut h, at[0][0] + Vec2::new(0.0, -200.0));
        assert!(h.state().view_tools.column.pts.is_empty());
        assert!(egui::Popup::is_any_open(&h.ctx));
    }

    #[test]
    fn a_placed_point_is_dragged_and_alt_turns_it_between_corner_and_curve() {
        for wilcom in [true, false] {
            let mut h = studio_with(wilcom);
            let at = ladder(&h);
            for pair in at {
                for p in pair {
                    click(&mut h, p);
                }
            }
            let to = at[1][0] + Vec2::new(0.0, -40.0);
            h.hover_at(at[1][0]);
            h.run_steps(1);
            h.drag_at(at[1][0]);
            h.run_steps(1);
            h.hover_at(to);
            h.run_steps(1);
            h.drop_at(to);
            h.run_steps(2);
            let s = h.state();
            assert_eq!(s.view_tools.column.pts.len(), 6, "moved, not added");
            let on = s.view.to_screen(s.canvas_rect, s.view_tools.column.pts[2].0);
            assert!((on - to).length() < 1.5);
            assert_eq!(s.view_tools.column.pts[2].1, wilcom, "still what it was clicked as");
            // Alt-click it: the other kind.
            h.run_steps(30);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
            h.run_steps(1);
            click(&mut h, to);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
            assert_eq!(h.state().view_tools.column.pts[2].1, !wilcom);
            assert_eq!(h.state().view_tools.column.pts.len(), 6);
        }
    }
}
