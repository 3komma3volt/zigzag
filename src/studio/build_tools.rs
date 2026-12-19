//! Shapes out of shapes, drawn on the canvas: the Shape Builder's group
//! (the Shape Builder and the Knife) and the Blob Brush. Each is one drag,
//! and what it does to the document is in `zigzag::document` (`knife`,
//! `blob`, `shape_builder`); here are the drags, what they show while
//! they're made, and their options. After VectorCraft's (and
//! Illustrator's):
//!
//! The tool's code is the editor's (`zigzag::editor::tools::build_tools`);
//! what's here is the build tools' keys, the studio's calls into them, and their tests through the window.
//!
//! - **Knife (K)**: draw a cut across shapes, open lines or satin columns: the selected ones,
//!   or with nothing selected, any it crosses. Alt at the press cuts along
//!   a straight line (Shift: in 45° steps). A cut has to go right across a
//!   shape to part it; its pieces are left selected.
//! - **Blob Brush (Shift+B)**: paint a filled shape in the selection's
//!   thread. Where the paint overlaps fills in that thread, they become
//!   one shape with it. `[` and `]` change the brush's size.
//! - **Shape Builder (Shift+M)**: with overlapping shapes selected, drag
//!   across their parts to make one shape of them, with the look of the
//!   shape in front where the drag began; click a part to make it a shape
//!   of its own. Alt takes parts away instead. Each shape keeps what's
//!   left of itself.
//! - **Eraser (Shift+E)**: rub out what's under the eraser: fills lose
//!   that area, lines are cut where it passes (`erase`). The selected
//!   objects, or with nothing selected, any. Alt at the press rubs out a
//!   box instead (Shift: a square). `[` and `]` change its size.
//! - **Paint Bucket (Shift+K)**: click inside an area that shapes or
//!   lines enclose (a face inside a traced outline) and it becomes a
//!   filled shape of its own (`paint_bucket`), as Photoshop's bucket pours
//!   into it: what lies inside it (an eye) is a hole in it, small breaks
//!   in the outline are closed, and it runs a little under the outline
//!   and is sewn before it.
//! - **Scissors**: click a path to cut it there (`scissors`): a closed one
//!   opens, an open one becomes two. The cut snaps to a point of the path
//!   near the click.

use crate::app::{Studio, Tool};
use eframe::egui::{self, Key};
#[allow(unused_imports)]
pub use zigzag::editor::tools::build_tools::*;

impl Studio {
    /// Escape calls off a drag of one of these tools; `[` and `]` size
    /// the Blob Brush.
    pub fn build_keys(&mut self, ctx: &egui::Context) -> bool {
        if !matches!(
            self.ws.tool,
            Tool::Knife | Tool::Blob | Tool::ShapeBuilder | Tool::Eraser
        )
            || ctx.egui_wants_keyboard_input()
        {
            return false;
        }
        if self.ws.view_tools.build.dragging()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.ws.view_tools.build.samples.clear();
            return true;
        }
        if matches!(self.ws.tool, Tool::Blob | Tool::Eraser) {
            let step = ctx.input_mut(|i| {
                let down = i.consume_key(egui::Modifiers::NONE, Key::OpenBracket);
                let up = i.consume_key(egui::Modifiers::NONE, Key::CloseBracket);
                f64::from(i8::from(up) - i8::from(down))
            });
            if step != 0.0 {
                let b = &mut self.ws.view_tools.build;
                let mm = if self.ws.tool == Tool::Blob {
                    &mut b.blob_mm
                } else {
                    &mut b.eraser_mm
                };
                *mm = (*mm + step * BLOB_STEP).clamp(*BLOB_MM.start(), *BLOB_MM.end());
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::app::{Studio, Tool};
    #[allow(unused_imports)]
    use crate::cursors::Glyph;
    #[allow(unused_imports)]
    use crate::icons::Icon;
    #[allow(unused_imports)]
    use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke};
    #[allow(unused_imports)]
    use zigzag::bezier;
    #[allow(unused_imports)]
    use zigzag::boolean;
    #[allow(unused_imports)]
    use std::rc::Rc;
    #[allow(unused_imports)]
    use zigzag::bezier::BezPath;
    #[allow(unused_imports)]
    use zigzag::document::{Erased, Face};
    #[allow(unused_imports)]
    use zigzag::geom::{P, Polyline};
    #[allow(unused_imports)]
    use zigzag::{i18n::tr, tr, trn};
    use super::*;
    use eframe::egui::Vec2;
    use crate::app::shape_bounds;
    use egui_kittest::Harness;
    use zigzag::params::Kind;
    use zigzag::svg::Geometry;

    /// A studio with filled squares, each `(x, y, side)` in design units
    /// (the first in red, the rest in blue), all showing.
    fn studio(squares: &[(f64, f64, f64)]) -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        for (k, &(x, y, w)) in squares.iter().enumerate() {
            let pts = [
                P::new(x, y),
                P::new(x + w, y),
                P::new(x + w, y + w),
                P::new(x, y + w),
            ];
            let color = if k == 0 { [200, 0, 0] } else { [0, 0, 200] };
            h.state_mut()
                .structural(|d| d.add_drawing(&pts, true, color, Kind::Fill).map(|_| ()))
                .unwrap();
        }
        h.state_mut().set_selection(&[]);
        h.state_mut().request_fit();
        h.run_steps(4);
        // (Room round them on the canvas, to start a drag from.)
        h.state_mut().ws.view.scale *= 0.5;
        h.run_steps(1);
        h
    }

    fn to(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        let s = h.state();
        s.ws.view.to_screen(s.ws.canvas_rect, p)
    }

    fn drag(h: &mut Harness<'_, Studio>, path: &[P]) {
        let at = to(h, path[0]);
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        for w in path.windows(2) {
            for k in 1..=6 {
                let at = to(h, w[0].lerp(w[1], k as f64 / 6.0));
                h.hover_at(at);
                h.run_steps(1);
            }
        }
        let end = to(h, path[path.len() - 1]);
        h.drop_at(end);
        h.run_steps(3);
    }

    fn click(h: &mut Harness<'_, Studio>, p: P) {
        let at = to(h, p);
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(3);
    }

    fn with_alt(h: &mut Harness<'_, Studio>, f: impl FnOnce(&mut Harness<'_, Studio>)) {
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.run_steps(1);
        f(h);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
    }

    /// Object `i`'s area, mm².
    fn mm2(h: &Harness<'_, Studio>, i: usize) -> f64 {
        let b = shape_bounds(&h.state().ed.doc.shapes[i]);
        // (These are boxes, or near enough to tell them apart by.)
        b.width() * b.height() / 100.0
    }

    #[test]
    fn hatching_stays_inside_the_part_and_its_holes_stay_clear() {
        let sq = |x: f32, y: f32, w: f32| {
            vec![
                Pos2::new(x, y),
                Pos2::new(x + w, y),
                Pos2::new(x + w, y + w),
                Pos2::new(x, y + w),
            ]
        };
        let rings = vec![sq(0.0, 0.0, 100.0), sq(40.0, 40.0, 20.0)];
        let lines = hatch(&rings, 5.0);
        assert!(lines.len() > 20, "{}", lines.len());
        for [a, b] in &lines {
            for p in [a, b] {
                assert!(p.x > -0.01 && p.x < 100.01 && p.y > -0.01 && p.y < 100.01);
            }
            // Its middle is in the square and out of the hole.
            let m = a.lerp(*b, 0.5);
            assert!(
                !(m.x > 41.0 && m.x < 59.0 && m.y > 41.0 && m.y < 59.0),
                "{m:?}"
            );
        }
        assert!(hatch(&[], 5.0).is_empty());
        // However big the part: no more lines than can be told apart.
        assert!(hatch(&[sq(0.0, 0.0, 100_000.0)], 5.0).len() <= 800);
    }

    #[test]
    fn k_and_a_drag_across_cut_a_shape_in_two() {
        let mut h = studio(&[(-200.0, -200.0, 400.0)]);
        h.key_press(Key::K);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Knife);
        assert_eq!(h.state().ws.view_tools.build_slot, Tool::Knife);
        let undo = h.state().ed.undo.len();
        // Into the shape and out again on the same side: nothing parts.
        drag(&mut h, &[P::new(-260.0, -80.0), P::new(0.0, -80.0)]);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        assert_eq!(h.state().ed.undo.len(), undo, "no step for no cut");
        assert!(
            h.state().ws.status.starts_with("Nothing cut"),
            "{}",
            h.state().ws.status
        );
        // Right across, a quarter of the way down: two pieces, selected.
        drag(&mut h, &[P::new(-260.0, -100.0), P::new(260.0, -100.0)]);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 2);
        assert_eq!(s.ed.undo.len(), undo + 1, "one step");
        assert_eq!(s.sel_indices().len(), 2);
        assert!(s.ws.view_tools.build.samples.is_empty());
        let mut areas = [mm2(&h, 0), mm2(&h, 1)];
        areas.sort_by(f64::total_cmp);
        assert!(
            (areas[0] - 400.0).abs() < 12.0 && (areas[1] - 1200.0).abs() < 12.0,
            "{areas:?}"
        );
        for sh in &h.state().ed.doc.shapes {
            assert_eq!(sh.color, [200, 0, 0]);
            assert!(matches!(sh.geometry, Geometry::Fill { .. }));
        }
        assert!(h.state().ed.design.stitch_count() > 100, "they sew");
        // With one piece selected, a cut across both parts only it.
        let small = if mm2(&h, 0) < mm2(&h, 1) { 0 } else { 1 };
        h.state_mut().set_selection(&[small]);
        h.run_steps(1);
        // Alt: straight from the press to where it's let go, however the
        // hand wanders on the way.
        with_alt(&mut h, |h| {
            drag(
                h,
                &[P::new(0.0, -260.0), P::new(120.0, 0.0), P::new(0.0, 260.0)],
            )
        });
        assert_eq!(
            h.state().ed.doc.shapes.len(),
            3,
            "the small piece in two, the other whole"
        );
        // Escape part way calls a cut off.
        h.state_mut().set_selection(&[]);
        h.run_steps(1);
        let (a, b) = (to(&h, P::new(-260.0, 100.0)), to(&h, P::new(0.0, 100.0)));
        h.hover_at(a);
        h.run_steps(1);
        h.drag_at(a);
        h.run_steps(1);
        h.hover_at(b);
        h.run_steps(1);
        assert!(h.state().ws.view_tools.build.dragging());
        h.key_press(Key::Escape);
        h.run_steps(1);
        assert!(!h.state().ws.view_tools.build.dragging());
        assert_eq!(
            h.state().ws.tool,
            Tool::Knife,
            "Escape took the cut, not the tool"
        );
        h.drop_at(to(&h, P::new(260.0, 100.0)));
        h.run_steps(2);
        assert_eq!(h.state().ed.doc.shapes.len(), 3);
    }

    #[test]
    fn shift_b_paints_a_fill_that_joins_what_it_touches() {
        let mut h = studio(&[(-300.0, -100.0, 200.0)]);
        // The square's thread for the paint.
        h.state_mut().set_selection(&[0]);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::B);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Blob);
        assert_eq!(h.state().ws.view_tools.brush_slot, Tool::Blob);
        // ] and [ size the brush.
        let size = h.state().ws.view_tools.build.blob_mm;
        h.key_press(Key::CloseBracket);
        h.key_press(Key::CloseBracket);
        h.run_steps(1);
        assert_eq!(h.state().ws.view_tools.build.blob_mm, size + 2.0 * BLOB_STEP);
        h.key_press(Key::OpenBracket);
        h.key_press(Key::OpenBracket);
        h.run_steps(1);
        assert_eq!(h.state().ws.view_tools.build.blob_mm, size);
        // From inside the square out to the right: the square grows.
        let uid = h.state().ed.doc.shapes[0].uid;
        let wide = shape_bounds(&h.state().ed.doc.shapes[0]).width();
        drag(&mut h, &[P::new(-200.0, 0.0), P::new(150.0, 0.0)]);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 1, "joined: nothing new");
        assert_eq!(s.ed.doc.shapes[0].uid, uid);
        assert!(shape_bounds(&s.ed.doc.shapes[0]).width() > wide + 200.0);
        assert_eq!(s.sel_indices(), vec![0]);
        assert_eq!(s.ed.undo.len(), 2, "the square, and the paint");
        // Clear of it: a fill of its own, in the same thread (the
        // selection's). A click paints a dab.
        click(&mut h, P::new(-200.0, 220.0));
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 2);
        let dab = s.sel_indices()[0];
        assert_eq!(s.ed.doc.shapes[dab].color, [200, 0, 0]);
        assert_eq!(s.ed.doc.shapes[dab].params.kind, Some(Kind::Fill));
        let b = shape_bounds(&s.ed.doc.shapes[dab]);
        let d = s.ws.view_tools.build.blob_mm * 10.0;
        assert!(
            (b.width() - d).abs() < 3.0 && (b.height() - d).abs() < 3.0,
            "{b:?}"
        );
    }

    #[test]
    fn shift_m_joins_the_parts_dragged_across() {
        // Two squares, the second half across the first and in front.
        let two = || {
            let mut h = studio(&[(-300.0, -200.0, 400.0), (-100.0, -200.0, 400.0)]);
            h.key_press_modifiers(egui::Modifiers::SHIFT, Key::M);
            h.run_steps(1);
            assert_eq!(h.state().ws.tool, Tool::ShapeBuilder);
            h
        };
        // Nothing selected: nothing to build from.
        let mut h = two();
        drag(&mut h, &[P::new(-200.0, 0.0), P::new(0.0, 0.0)]);
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
        assert_eq!(h.state().ed.undo.len(), 2);
        // Both selected, a drag from the first's own part into the
        // overlap: that's one shape, in the first's thread; the second
        // keeps the rest of itself.
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(2);
        drag(&mut h, &[P::new(-200.0, 0.0), P::new(0.0, 0.0)]);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 2);
        assert_eq!(s.ed.undo.len(), 3, "one step");
        assert_eq!(s.sel_indices().len(), 2, "both still selected, to go on");
        let red = s
            .ed.doc
            .shapes
            .iter()
            .position(|x| x.color == [200, 0, 0])
            .unwrap();
        let blue = 1 - red;
        assert!((mm2(&h, red) - 1600.0).abs() < 30.0, "{}", mm2(&h, red));
        assert!((mm2(&h, blue) - 800.0).abs() < 30.0, "{}", mm2(&h, blue));
        // Alt-click what's left of the second: it's taken away.
        with_alt(&mut h, |h| click(h, P::new(200.0, 0.0)));
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        assert_eq!(h.state().ed.doc.shapes[0].color, [200, 0, 0]);
        // A click on the overlap makes it a shape of its own, in the
        // thread of the one in front.
        let mut h = two();
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(2);
        click(&mut h, P::new(0.0, 0.0));
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 3);
        assert_eq!(
            s.ed.doc
                .shapes
                .iter()
                .filter(|x| x.color == [0, 0, 200])
                .count(),
            2
        );
        assert_eq!(s.sel_indices().len(), 3);
        // A drag across nothing of theirs: nothing, and no step.
        let undo = h.state().ed.undo.len();
        drag(&mut h, &[P::new(-200.0, 400.0), P::new(0.0, 400.0)]);
        assert_eq!(h.state().ed.undo.len(), undo);
        assert_eq!(h.state().ed.doc.shapes.len(), 3);
    }

    #[test]
    fn the_shape_builder_works_on_the_selection_however_the_order_changes() {
        // Two overlapping squares, selected, and a third over both that
        // isn't; then the third is moved to be sewn first.
        let mut h = studio(&[
            (-300.0, -200.0, 400.0),
            (-100.0, -200.0, 400.0),
            (-350.0, -250.0, 700.0),
        ]);
        h.state_mut().ed.doc.shapes[2].color = [0, 200, 0];
        h.state_mut().set_selection(&[0, 1]);
        h.state_mut().set_tool(Tool::ShapeBuilder);
        h.run_steps(2);
        assert!(h.state_mut().move_layers(&[2], 0));
        h.run_steps(2);
        let green = |h: &Harness<'_, Studio>| -> (usize, f64) {
            let s = h.state();
            let i = s
                .ed.doc
                .shapes
                .iter()
                .position(|x| x.color == [0, 200, 0])
                .unwrap();
            (i, mm2(h, i))
        };
        let (at, was) = green(&h);
        assert_eq!(at, 0);
        click(&mut h, P::new(0.0, 0.0));
        // The overlap of the two is a shape of its own; the third is as
        // it was, and not selected.
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 4);
        let (at, now) = green(&h);
        assert_eq!(at, 0);
        assert!((now - was).abs() < 1.0, "{now} for {was}");
        assert!(!s.sel_indices().contains(&at));
        assert_eq!(s.sel_indices().len(), 3);
    }

    #[test]
    fn space_and_a_drag_pans_and_nothing_is_cut_painted_or_built() {
        let mut h = studio(&[(-300.0, -200.0, 400.0), (-100.0, -200.0, 400.0)]);
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(2);
        for tool in [Tool::Knife, Tool::Blob, Tool::ShapeBuilder, Tool::Eraser, Tool::Scissors] {
            h.state_mut().set_tool(tool);
            h.run_steps(1);
            let undo = h.state().ed.undo.len();
            h.key_down(Key::Space);
            h.run_steps(1);
            drag(&mut h, &[P::new(-200.0, 0.0), P::new(0.0, 0.0)]);
            h.key_up(Key::Space);
            h.run_steps(2);
            let s = h.state();
            assert_eq!(s.ed.undo.len(), undo, "{tool:?}");
            assert_eq!(s.ed.doc.shapes.len(), 2, "{tool:?}");
            assert_eq!(s.sel_indices().len(), 2, "{tool:?}");
        }
        // A click on a shape that stands clear of the other is no step.
        let mut h = studio(&[(-300.0, -200.0, 100.0), (100.0, -200.0, 100.0)]);
        h.state_mut().set_selection(&[0, 1]);
        h.state_mut().set_tool(Tool::ShapeBuilder);
        h.run_steps(2);
        let undo = h.state().ed.undo.len();
        click(&mut h, P::new(-250.0, -150.0));
        assert_eq!(h.state().ed.undo.len(), undo);
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
    }

    #[test]
    fn shift_e_and_a_drag_rub_out_a_band_and_part_the_shape() {
        let mut h = studio(&[(-200.0, -200.0, 400.0)]);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::E);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Eraser);
        assert_eq!(h.state().ws.view_tools.build_slot, Tool::Eraser);
        // [ and ] size it.
        let was = h.state().ws.view_tools.build.eraser_mm;
        h.key_press(Key::CloseBracket);
        h.run_steps(1);
        assert_eq!(h.state().ws.view_tools.build.eraser_mm, was + BLOB_STEP);
        h.state_mut().ws.view_tools.build.eraser_mm = 4.0;
        let undo = h.state().ed.undo.len();
        // Off to the side: nothing, and no step.
        drag(&mut h, &[P::new(-400.0, 300.0), P::new(-300.0, 300.0)]);
        assert_eq!(h.state().ed.undo.len(), undo, "{}", h.state().ws.status);
        // A nibble at an edge: the same object, less a bite.
        drag(&mut h, &[P::new(-260.0, 0.0), P::new(-190.0, 0.0)]);
        assert_eq!(h.state().ed.doc.shapes.len(), 1, "{}", h.state().ws.status);
        assert_eq!(h.state().ed.undo.len(), undo + 1);
        // Right across: two pieces, with the band between them.
        drag(&mut h, &[P::new(0.0, -260.0), P::new(0.0, 260.0)]);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 2, "{}", s.ws.status);
        assert_eq!(s.ed.undo.len(), undo + 2, "one step a stroke");
        let (a, b) = (shape_bounds(&s.ed.doc.shapes[0]), shape_bounds(&s.ed.doc.shapes[1]));
        let gap = (b.min.x - a.max.x).max(a.min.x - b.max.x);
        assert!((gap - 40.0).abs() < 2.0, "a 4 mm band: {gap}");
    }

    #[test]
    fn the_eraser_with_alt_rubs_out_a_box_and_cuts_lines() {
        let mut h = studio(&[(-300.0, -200.0, 100.0)]);
        h.state_mut()
            .structural(|d| {
                d.add_drawing(&[P::new(-300.0, 100.0), P::new(300.0, 100.0)], false, [0, 0, 0], Kind::Run)
                    .map(|_| ())
            })
            .unwrap();
        h.state_mut().set_selection(&[]);
        h.state_mut().set_tool(Tool::Eraser);
        h.run_steps(2);
        // A box round the square, and across the line.
        with_alt(&mut h, |h| {
            drag(h, &[P::new(-320.0, -220.0), P::new(-180.0, 140.0)]);
        });
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 1, "the square gone: {}", s.ws.status);
        let line = &s.ed.doc.shapes[0];
        let Geometry::Stroke { lines, .. } = &line.geometry else {
            panic!("the line is left")
        };
        let xs: Vec<f64> = lines.iter().flat_map(|(l, _)| l.iter().map(|p| p.x)).collect();
        let lo = xs.iter().copied().fold(f64::MAX, f64::min);
        assert!((lo - -180.0).abs() < 2.0, "cut at the box's edge: {lo}");
    }

    #[test]
    fn cut_lines_pen_curves_and_curvature_arcs_in_the_editor() {
        use crate::commands::Action;
        use crate::shapes::ShapeKind;
        use zigzag::document::Pathfinder;

        for draw in [Tool::Shape, Tool::Pen, Tool::Curvature] {
            let mut h = studio(&[]);
            h.state_mut().prefs.smart_guides = false;
            h.state_mut().set_tool(draw);
            h.state_mut().ws.shapes.kind = ShapeKind::Line;
            h.state_mut().ws.view.scale = 8.;
            h.run_steps(2);
            let (start, end) = (P::new(-180., 50.), P::new(180., 50.));
            match draw {
                Tool::Shape => drag(&mut h, &[start, end]),
                Tool::Pen => {
                    drag(&mut h, &[start, P::new(-80., -90.)]);
                    drag(&mut h, &[end, P::new(280., 190.)]);
                }
                _ => {
                    click(&mut h, start);
                    click(&mut h, P::new(0., -80.));
                    click(&mut h, end);
                }
            }
            if draw != Tool::Shape {
                h.key_press(Key::Enter);
                h.run_steps(3);
            }
            let original = h.state().ed.doc.edit_path(0).unwrap();
            let color = h.state().ed.doc.shapes[0].color;
            let mid = zigzag::bezier::Measured::new(&original[0]).unwrap().at(0.5).0;
            assert_eq!(
                original[0].anchors.iter().any(|a| a.has_handles()),
                draw != Tool::Shape
            );
            for tool in [Tool::Knife, Tool::Scissors, Tool::PathEraser, Tool::Eraser] {
                h.state_mut().set_selection(&[0]);
                h.state_mut().set_tool(tool);
                h.run_steps(2);
                let undo = h.state().ed.undo.len();
                if tool == Tool::Scissors {
                    click(&mut h, mid);
                } else {
                    drag(&mut h, &[mid - P::new(0., 80.), mid + P::new(0., 80.)]);
                }
                let erased = matches!(tool, Tool::PathEraser | Tool::Eraser);
                if erased {
                    assert_eq!(
                        h.state().ed.doc.edit_path(0).unwrap().len(),
                        2,
                        "{draw:?} {tool:?}"
                    );
                    h.state_mut().run_action(Action::Pathfinder(Pathfinder::Divide));
                    h.run_steps(1);
                }
                let s = h.state();
                assert_eq!(s.sel_indices(), vec![0, 1], "{draw:?} {tool:?} {}", s.ws.status);
                assert_eq!(s.ed.undo.len(), undo + 1 + usize::from(erased));
                let mut ends = Vec::new();
                for i in 0..2 {
                    let path = s.ed.doc.edit_path(i).unwrap();
                    assert_eq!(path.len(), 1);
                    assert!(!path[0].closed);
                    assert_eq!(s.ed.doc.shapes[i].params.kind, Some(Kind::Run));
                    assert_eq!(s.ed.doc.shapes[i].color, color);
                    assert!(!s.ed.design.shape_stitches(i).is_empty());
                    let a = &path[0].anchors;
                    if draw != Tool::Shape {
                        assert!(a.iter().any(|p| p.has_handles()), "{draw:?} {tool:?}");
                    }
                    ends.push(if i == 0 { a.last().unwrap().p } else { a[0].p });
                }
                assert_eq!(ends[0].dist(ends[1]) > 1., erased, "{draw:?} {tool:?}");
                for _ in 0..=usize::from(erased) {
                    h.state_mut().apply_history(crate::app::History::Undo);
                }
                h.run_steps(1);
                assert_eq!(h.state().ed.doc.edit_path(0).unwrap(), original);
            }
        }
    }

    #[test]
    fn a_cut_across_a_satin_column_leaves_two_editable_columns() {
        for tool in [Tool::Knife, Tool::Scissors, Tool::PathEraser, Tool::Eraser] {
            let mut h = studio(&[]);
            h.state_mut()
                .structural(|d| {
                    let pair = |x, y| [(P::new(x, y), false), (P::new(x, y + 40.), false)];
                    let pairs = [
                        pair(-200., 80.),
                        pair(-80., -10.),
                        pair(80., -10.),
                        pair(200., 80.),
                    ];
                    let i = d.add_column(&pairs, [180, 0, 0])?;
                    let mut path = d.edit_path(i)?;
                    let (_, k) = zigzag::bezier::split(&mut path, 0, 1, 0.5);
                    path[0].anchors[k].p.y -= 5.;
                    d.set_path(i, &path)
                })
                .unwrap();
            h.state_mut().set_selection(&[0]);
            h.state_mut().set_tool(tool);
            h.state_mut().request_fit();
            h.run_steps(3);
            h.state_mut().ws.view.scale *= 0.5;
            h.run_steps(1);
            let was = h.state().ed.doc.edit_path(0).unwrap();
            let undo = h.state().ed.undo.len();
            if tool == Tool::Scissors {
                click(&mut h, was[0].anchors[2].p);
            } else {
                drag(&mut h, &[P::new(0., -80.), P::new(0., 80.)]);
            }
            let s = h.state();
            assert_eq!(s.sel_indices(), vec![0, 1], "{tool:?} {}", s.ws.status);
            assert_eq!(s.ed.undo.len(), undo + 1);
            for i in 0..2 {
                let shape = &s.ed.doc.shapes[i];
                assert_eq!(shape.params.rails, Some((1, 2)));
                assert_eq!(shape.params.kind, Some(Kind::Satin));
                assert_eq!(shape.color, [180, 0, 0]);
                assert_eq!(s.ed.doc.edit_path(i).unwrap().len(), 3, "two rails and a rung");
                assert!(!s.ed.design.shape_stitches(i).is_empty());
            }
            h.state_mut().apply_history(crate::app::History::Undo);
            h.run_steps(1);
            assert_eq!(h.state().ed.doc.shapes.len(), 1);
            assert_eq!(h.state().ed.doc.edit_path(0).unwrap(), was);
        }
    }

    #[test]
    fn the_scissors_cut_a_line_in_two_and_open_a_shape() {
        let mut h = studio(&[(-300.0, -200.0, 200.0)]);
        h.state_mut()
            .structural(|d| {
                d.add_drawing(&[P::new(-300.0, 20.0), P::new(300.0, 20.0)], false, [0, 0, 0], Kind::Run)
                    .map(|_| ())
            })
            .unwrap();
        h.state_mut().set_selection(&[]);
        h.state_mut().set_tool(Tool::Scissors);
        h.run_steps(2);
        assert_eq!(h.state().ws.view_tools.build_slot, Tool::Scissors);
        let undo = h.state().ed.undo.len();
        // Off every outline: nothing.
        click(&mut h, P::new(0.0, -100.0));
        assert_eq!(h.state().ed.undo.len(), undo);
        // On the line: two lines, sewn one after the other, both selected.
        click(&mut h, P::new(-50.0, 21.0));
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 3, "{}", s.ws.status);
        assert_eq!(s.ed.undo.len(), undo + 1);
        assert_eq!(s.sel_indices(), vec![1, 2]);
        let ends: Vec<f64> = [1, 2]
            .iter()
            .map(|&i| shape_bounds(&s.ed.doc.shapes[i]).max.x)
            .collect();
        assert!((ends[0] - -50.0).abs() < 3.0, "cut where clicked: {ends:?}");
        // On the square's outline: opened there, the same object.
        h.state_mut().set_selection(&[]);
        click(&mut h, P::new(-200.0, -200.0));
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), 3, "{}", s.ws.status);
        let path = s.ed.doc.edit_path(0).unwrap();
        assert!(!path[0].closed, "opened");
        assert!(path[0].anchors[0].p.dist(P::new(-200.0, -200.0)) < 3.0);
    }

    #[test]
    fn the_scissors_cut_the_outline_a_line_ends_on() {
        let mut h = studio(&[(-200.0, -200.0, 400.0)]);
        // A line in front, from outside the square to its left edge.
        h.state_mut()
            .structural(|d| {
                d.add_drawing(&[P::new(-400.0, 0.0), P::new(-200.0, 0.0)], false, [0, 0, 0], Kind::Run)
                    .map(|_| ())
            })
            .unwrap();
        let line = h.state().ed.doc.edit_path(1).unwrap();
        for sel in [vec![], vec![1]] {
            h.state_mut().set_selection(&sel);
            h.state_mut().set_tool(Tool::Scissors);
            h.run_steps(2);
            let undo = h.state().ed.undo.len();
            // The line's other end, on nothing: it isn't cut, not even
            // just inside it.
            click(&mut h, P::new(-398.0, 0.0));
            assert_eq!(h.state().ed.undo.len(), undo, "{sel:?}");
            click(&mut h, P::new(-200.0, 0.0));
            let s = h.state();
            assert_eq!(s.ed.undo.len(), undo + 1, "{sel:?} {}", s.ws.status);
            let square = s.ed.doc.edit_path(0).unwrap();
            assert!(!square[0].closed, "the square is opened there");
            assert!(square[0].anchors[0].p.dist(P::new(-200.0, 0.0)) < 1.0);
            assert_eq!(s.ed.doc.edit_path(1).unwrap(), line, "the line is as it was");
            h.state_mut().apply_history(crate::app::History::Undo);
            h.run_steps(1);
        }
    }

    #[test]
    fn undo_during_a_drag_keeps_what_can_be_redone() {
        for tool in [Tool::Eraser, Tool::Knife, Tool::Blob, Tool::ShapeBuilder, Tool::Brush, Tool::Pencil, Tool::Shape, Tool::PathEraser, Tool::Smooth] {
            let mut h = studio(&[(-200.0, -200.0, 400.0), (-100.0, -100.0, 300.0), (-50.0, -50.0, 100.0)]);
            h.state_mut().set_selection(&[0, 1]);
            h.state_mut().set_tool(tool);
            h.run_steps(2);
            let undo = h.state().ed.undo.len();
            let pts: Vec<Pos2> = (0..=8)
                .map(|k| {
                    let s = h.state();
                    s.ws.view.to_screen(s.ws.canvas_rect, P::new(-260.0 + 60.0 * k as f64, -150.0 + 30.0 * k as f64))
                })
                .collect();
            h.hover_at(pts[0]);
            h.run_steps(1);
            h.drag_at(pts[0]);
            h.run_steps(1);
            for &p in &pts[1..5] {
                h.hover_at(p);
                h.run_steps(1);
            }
            assert!(h.state().ws.has_active_gesture(), "{tool:?}");
            assert!(h.state_mut().apply_history(crate::app::History::Undo));
            assert_eq!(h.state().ed.redo.len(), 1);
            for &p in &pts[5..] {
                h.hover_at(p);
                h.run_steps(1);
            }
            h.drop_at(pts[8]);
            h.run_steps(3);
            let s = h.state();
            assert_eq!(s.ed.doc.shapes.len(), 2, "{tool:?}: {}", s.ws.status);
            assert_eq!((s.ed.undo.len(), s.ed.redo.len()), (undo - 1, 1), "{tool:?}");
            assert!(h.state_mut().apply_history(crate::app::History::Redo));
            assert_eq!(h.state().ed.doc.shapes.len(), 3, "{tool:?}");
        }
    }

    #[test]
    fn shift_k_and_a_click_fill_what_four_bars_enclose() {
        let mut h = studio(&[]);
        // Four bars round a square 400 units across, and a dot inside.
        for (x, y, w, ht) in [
            (-250.0, -250.0, 500.0, 50.0),
            (-250.0, 200.0, 500.0, 50.0),
            (-250.0, -250.0, 50.0, 500.0),
            (200.0, -250.0, 50.0, 500.0),
            (90.0, 90.0, 20.0, 20.0),
        ] {
            let pts = [P::new(x, y), P::new(x + w, y), P::new(x + w, y + ht), P::new(x, y + ht)];
            h.state_mut()
                .structural(|d| d.add_drawing(&pts, true, [20, 20, 20], Kind::Fill).map(|_| ()))
                .unwrap();
        }
        h.state_mut().set_selection(&[]);
        h.state_mut().request_fit();
        h.run_steps(4);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::K);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::PaintBucket);
        // Outside them all: nothing.
        let undo = h.state().ed.undo.len();
        click(&mut h, P::new(400.0, 400.0));
        assert_eq!(h.state().ed.undo.len(), undo);
        assert_eq!(h.state().ed.doc.shapes.len(), 5);
        click(&mut h, P::new(0.0, 0.0));
        let s = h.state();
        assert_eq!(s.ed.undo.len(), undo + 1);
        assert_eq!(s.ed.doc.shapes.len(), 6);
        let sel = s.sel_indices();
        assert_eq!(sel.len(), 1);
        let new = &s.ed.doc.shapes[sel[0]];
        assert!(matches!(new.geometry, Geometry::Fill { .. }));
        // Sewn before the bars round it, the dot a hole in it.
        assert_eq!(sel[0], 0);
        let b = shape_bounds(new);
        assert!(b.width() > 400.0 && b.width() < 420.0, "{b:?}");
        let Geometry::Fill { rings, rule } = &new.geometry else { unreachable!() };
        assert!(zigzag::geom::point_inside(rings, *rule, P::new(0.0, 0.0)));
        assert!(!zigzag::geom::point_inside(rings, *rule, P::new(100.0, 100.0)));
    }

    /// Finding the areas of a design with a lot in it takes a while: the
    /// window goes on meanwhile, and a click made before they're found
    /// fills once they are. The same spot isn't filled twice.
    #[test]
    fn the_paint_bucket_finds_areas_while_the_window_goes_on() {
        let mut rings = String::new();
        for k in 0..64 {
            let (x, y) = (f64::from(k % 8) * 12.0, f64::from(k / 8) * 12.0);
            let round = |r: f64| -> String {
                (0..90)
                    .map(|a| {
                        let a = f64::from(a) * 4f64.to_radians();
                        format!("{} {} ", x + 5.0 + r * a.cos(), y + 5.0 + r * a.sin())
                    })
                    .collect()
            };
            rings += &format!(r##"<path d="M{}Z M{}Z" fill="#203040" fill-rule="evenodd"/>"##, round(5.0), round(3.8));
        }
        let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="94mm" height="94mm" viewBox="0 0 94 94">{rings}</svg>"##);
        let mut h = studio(&[]);
        h.state_mut().set_document(zigzag::document::Document::from_svg(&svg, "rings", None).unwrap());
        h.run_steps(4);
        h.state_mut().set_tool(Tool::PaintBucket);
        h.state_mut().ws.view_tools.build.bucket_gap_mm = 2.0;
        let n = h.state().ed.doc.shapes.len();
        // (In the middle of the first ring.)
        let b = shape_bounds(&h.state().ed.doc.shapes[0]);
        let mid = b.min.lerp(b.max, 0.5);
        click(&mut h, mid);
        assert_eq!(h.state().ed.doc.shapes.len(), n, "not found yet");
        // A click waiting for the worker can be abandoned as a drag can.
        assert!(h.state().ws.has_active_gesture());
        h.state_mut().set_tool(Tool::Select);
        assert!(!h.state().ws.has_active_gesture());
        h.state_mut().set_tool(Tool::PaintBucket);
        click(&mut h, mid);
        assert!(h.state().ws.has_active_gesture());
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(!h.state().ws.has_active_gesture());
        assert_eq!(h.state().ed.doc.shapes.len(), n);
        assert_eq!(h.state().ws.tool, Tool::PaintBucket);
        click(&mut h, mid);
        let t = std::time::Instant::now();
        while h.state().ed.doc.shapes.len() == n && t.elapsed().as_secs() < 60 {
            h.step();
        }
        assert_eq!(h.state().ed.doc.shapes.len(), n + 1);
        let s = h.state();
        let new = shape_bounds(&s.ed.doc.shapes[s.sel_indices()[0]]);
        assert!(new.min.dist(b.min) < 20.0 && new.width() < b.width(), "{new:?} in {b:?}");
        click(&mut h, mid);
        let t = std::time::Instant::now();
        while h.state().ws.status.starts_with("Finding") && t.elapsed().as_secs() < 60 {
            h.step();
        }
        assert!(h.state().ws.status.starts_with("Nothing encloses"), "{}", h.state().ws.status);
        assert_eq!(h.state().ed.doc.shapes.len(), n + 1);
    }
}
