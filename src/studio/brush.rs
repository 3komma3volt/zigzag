//! The Brush: see `zigzag::editor::tools::brush`. What's here are its
//! tests, through the window.

#[cfg(test)]
mod tests {
    use crate::app::Studio;
    use eframe::egui::{self, Pos2, Vec2};
    use zigzag::params::Kind;
    use crate::app::Tool;
    use egui::Key;
    use egui_kittest::Harness;

    #[test]
    fn b_paints_a_smooth_satin_line() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.key_press(Key::B);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Brush);
        let c = h.state().ws.canvas_rect.center();
        // A wobbly wave, painted.
        let at = |k: usize| {
            let t = k as f32 / 60.0;
            c + Vec2::new(
                -200.0 + t * 400.0,
                (t * std::f32::consts::TAU).sin() * 60.0
                    + if k.is_multiple_of(2) { 1.5 } else { -1.5 },
            )
        };
        h.hover_at(at(0));
        h.run_steps(1);
        h.drag_at(at(0));
        h.run_steps(1);
        for k in 1..=60 {
            h.hover_at(at(k));
            h.run_steps(1);
        }
        h.drop_at(at(60));
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let s = &h.state().ed.doc.shapes[0];
        assert_eq!(s.params.kind, Some(Kind::Satin));
        let zigzag::svg::Geometry::Stroke { width, .. } = &s.geometry else {
            panic!("a stroke: {:?}", s.geometry);
        };
        assert!((width - 20.0).abs() < 0.5, "2 mm wide: {width}");
        let path = h.state().ed.doc.edit_path(0).unwrap();
        assert!(!path[0].closed);
        assert!(
            path[0].anchors.len() <= 8,
            "smoothed to a few points: {}",
            path[0].anchors.len()
        );
        assert_eq!(h.state().ed.undo.len(), 1);
        assert!(h.state().ed.design.stitch_count() > 50, "it sews");
    }

    /// The Pencil draws a filled shape by default, closed though the
    /// stroke wasn't; with Line, a running stitch left open.
    #[test]
    fn the_pencil_draws_a_filled_shape_closed_for_you() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.state_mut().set_tool(Tool::Pencil);
        h.run_steps(1);
        let c = h.state().ws.canvas_rect.center();
        // Most of a circle, left open.
        let at = |k: usize| {
            let t = k as f32 / 60.0 * std::f32::consts::TAU * 0.8;
            c + Vec2::new(t.cos(), t.sin()) * 150.0
        };
        let draw = |h: &mut Harness<'_, Studio>| {
            h.hover_at(at(0));
            h.run_steps(1);
            h.drag_at(at(0));
            h.run_steps(1);
            for k in 1..=60 {
                h.hover_at(at(k));
                h.run_steps(1);
            }
            h.drop_at(at(60));
            h.run_steps(3);
        };
        draw(&mut h);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let s = &h.state().ed.doc.shapes[0];
        assert_eq!(s.params.kind, Some(Kind::Fill));
        assert!(matches!(s.geometry, zigzag::svg::Geometry::Fill { .. }), "filled: {:?}", s.geometry);
        assert!(h.state().ed.design.stitch_count() > 100, "it sews");
        // (No settings: the stitch type, set after, is the one setting.)
        assert!(h.state().ws.tool_bar().is_none());
    }

    #[test]
    fn alt_paints_a_straight_line_and_shift_levels_it() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.key_press(Key::B);
        h.run_steps(1);
        let c = h.state().ws.canvas_rect.center();
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT | egui::Modifiers::SHIFT));
        h.hover_at(c);
        h.run_steps(1);
        h.drag_at(c);
        h.run_steps(1);
        // A wobbly path on: only where it ends counts.
        for k in 1..=20 {
            h.hover_at(c + Vec2::new(k as f32 * 10.0, if k % 2 == 0 { 30.0 } else { -10.0 }));
            h.run_steps(1);
        }
        let end = c + Vec2::new(200.0, 16.0);
        h.hover_at(end);
        h.run_steps(1);
        h.drop_at(end);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let path = h.state().ed.doc.edit_path(0).unwrap();
        let a = &path[0].anchors;
        assert_eq!(a.len(), 2, "one straight line: {a:?}");
        assert!((a[1].p.y - a[0].p.y).abs() < 1e-6, "level: {a:?}");
        assert!(a[1].p.x - a[0].p.x > 100.0);
    }

    #[test]
    fn painting_doesnt_widen_the_right_dock() {
        use crate::dock::PanelId;
        // The dock made as narrow as it goes, without the Stitch and
        // Document panels (whose rows are the widest): the painted line's
        // Transform form is wider than anything there before.
        let mut s = Studio::with_file(None, None);
        s.dock.toggle(PanelId::Stitch);
        s.dock.toggle(PanelId::Document);
        let size = Vec2::new(1180.0, 820.0);
        let mut h = Harness::builder()
            .with_size(size)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), s);
        h.run_steps(2);
        let edge = Pos2::new(h.state().ws.canvas_rect.max.x + 1.0, 400.0);
        let to = edge + Vec2::new(200.0, 0.0);
        h.hover_at(edge);
        h.run_steps(1);
        h.drag_at(edge);
        h.run_steps(1);
        h.hover_at(to);
        h.run_steps(1);
        h.drop_at(to);
        h.run_steps(3);
        let width = |h: &Harness<'_, Studio>| size.x - h.state().ws.canvas_rect.max.x;
        let before = width(&h);
        assert!(before < 330.0, "narrower than the form needs: {before}");
        h.key_press(Key::B);
        h.run_steps(1);
        let c = h.state().ws.canvas_rect.center();
        let at = |k: usize| c + Vec2::new(-150.0 + k as f32 * 10.0, (k as f32 / 5.0).sin() * 30.0);
        h.hover_at(at(0));
        h.run_steps(1);
        h.drag_at(at(0));
        h.run_steps(1);
        for k in 1..=30 {
            h.hover_at(at(k));
            h.run_steps(1);
            assert_eq!(width(&h), before, "while painting");
        }
        h.drop_at(at(30));
        h.run_steps(5);
        assert_eq!(h.state().sel_indices(), vec![0], "the line is selected");
        assert_eq!(width(&h), before, "with the line's settings showing");
    }
}
