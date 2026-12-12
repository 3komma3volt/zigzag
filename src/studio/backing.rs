//! Choose the same plan for the stitch renderer and the drag transform.
//! A preview has its own mesh cache key even if no block changed size.

use crate::app::Studio;
use zigzag::design::Design;

impl Studio {
    pub(crate) fn canvas_plan(&self) -> (&Design, u64) {
        if let Some((key, plan)) = self.recolor_shown() {
            return (plan, key);
        }
        if self.player.is_none()
            && !self.ws.drag.as_ref().is_some_and(|d| d.copy)
            && let Some(preview) = &self.ed.drag_preview
        {
            return (&preview.plan, !self.ed.replans);
        }
        (&self.ed.design, self.ed.replans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shape_bounds;
    use eframe::egui::Vec2;
    use egui_kittest::Harness;
    use zigzag::document::Document;
    use zigzag::geom::P;

    /// A red square with a blue disc on it, a green square beside them
    /// (not under the disc), and a yellow square sewn over the disc.
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
        <rect id="under" x="10" y="10" width="40" height="40" fill="#c00000"/>
        <rect id="beside" x="60" y="10" width="20" height="20" fill="#00a000"/>
        <circle id="disc" cx="30" cy="30" r="10" fill="#0000c0"/>
        <rect id="over" x="28" y="28" width="4" height="4" fill="#c0c000"/>
    </svg>"##;

    fn doc() -> Document {
        let mut d = Document::from_svg(SVG, "t", None).unwrap();
        d.settings.remove_overlaps = true;
        d
    }

    fn sewn_near(plan: &Design, i: usize, center: P, radius: f64) -> usize {
        plan.blocks
            .iter()
            .zip(&plan.block_shapes)
            .filter(|(_, owners)| owners.contains(&i))
            .flat_map(|(b, _)| &b.runs)
            .flat_map(|r| &r.pts)
            .filter(|p| p.dist(center) < radius)
            .count()
    }

    fn lift(d: &Document, carried: &[usize]) -> Option<Design> {
        let mut s = Studio::with_file(None, None);
        s.set_document(d.clone());
        s.replan();
        s.set_selection(carried);
        s.begin_drag(None, P::default());
        s.update_drag(P::new(60., 20.), Default::default());
        s.ed.drag_preview.map(|p| p.plan)
    }

    #[test]
    fn only_overlaps_between_the_two_groups_are_restored() {
        let mut d = doc();
        assert!(lift(&d, &[1]).is_none());
        assert!(lift(&d, &[0, 2, 3]).is_none());
        let c = shape_bounds(&d.shapes[2]).center();
        let plan = d.plan();
        let preview = lift(&d, &[2]).unwrap();
        // The disc itself is no longer cut by the stationary yellow square.
        assert_eq!(sewn_near(&plan, 2, c, 12.0), 0);
        assert!(sewn_near(&preview, 2, c, 12.0) > 0);
        // The square still covers the base.
        assert_eq!(sewn_near(&preview, 0, c, 12.0), 0);
        d.settings.remove_overlaps = false;
        assert!(lift(&d, &[2]).is_none());
        d.settings.remove_overlaps = true;
        d.shapes[2].params.hide = Some(true);
        assert!(lift(&d, &[2]).is_none());
    }

    #[test]
    fn a_completely_covered_layer_reappears_in_order_and_still_cuts_the_base() {
        let svg = SVG.replace(
            r#"<circle id="disc""#,
            r##"<rect id="middle" x="25" y="25" width="10" height="10" fill="#00c0c0"/><circle id="disc""##,
        );
        let d = Document::from_svg(&svg, "t", None).unwrap();
        let plan = d.plan();
        let (middle, disc) = (2, 3);
        assert_eq!(plan.per_shape[middle], 0);
        let c = shape_bounds(&d.shapes[disc]).center();
        let preview = lift(&d, &[disc, 4]).unwrap();
        assert!(sewn_near(&preview, middle, c, 38.0) > 5);
        assert_eq!(sewn_near(&preview, 0, c, 38.0), 0);
        assert!(sewn_near(&preview, 0, c - P::new(73.0, 0.0), 20.0) > 0);
        let position = |i| {
            preview
                .block_shapes
                .iter()
                .position(|v| v.contains(&i))
                .unwrap()
        };
        assert!(position(0) < position(middle) && position(middle) < position(disc));
    }

    #[test]
    fn replacing_one_fill_preserves_its_same_thread_neighbor() {
        let mut d = doc();
        d.shapes[1].color = d.shapes[0].color;
        let plan = d.plan();
        assert!(
            plan.block_shapes
                .iter()
                .any(|v| v.contains(&0) && v.contains(&1))
        );
        let preview = lift(&d, &[2]).unwrap();
        let c = shape_bounds(&d.shapes[1]).center();
        assert!(sewn_near(&preview, 1, c, 80.0) > 10);
        assert_eq!(
            preview
                .block_shapes
                .iter()
                .filter(|v| v.contains(&0))
                .count(),
            1
        );
    }

    #[test]
    fn a_second_drag_before_the_worker_answers_keeps_the_first_hole_filled() {
        let mut s = Studio::with_file(None, None);
        s.set_document(doc());
        s.replan();
        s.ed.planner.slow = true;
        s.set_selection(&[2]);
        let old = shape_bounds(&s.ed.doc.shapes[2]).center();
        let probe = old - P::new(55.0, 0.0);
        let away = old + P::new(0.0, 420.0);
        s.begin_drag(None, old);
        s.update_drag(away, Default::default());
        s.end_drag();
        assert!(sewn_near(s.canvas_plan().0, 0, probe, 28.0) > 5);
        // The disc now overlaps nothing. The original routed plan still
        // has the hole, even though the new gesture starts in empty space.
        s.begin_drag(None, away);
        s.update_drag(away - P::new(0.0, 100.0), Default::default());
        assert!(sewn_near(s.canvas_plan().0, 0, probe, 28.0) > 5);
        assert_eq!(sewn_near(&s.ed.design, 0, probe, 28.0), 0);
        s.end_drag();
        s.replan();
        assert!(s.ed.drag_preview.is_none());
        assert!(sewn_near(&s.ed.design, 0, probe, 28.0) > 5);
    }

    #[test]
    fn a_drag_is_backed_until_its_stitches_are_planned() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 900.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().set_document(doc());
        h.run_steps(4);
        let disc = h.state().ed.names.iter().position(|n| n == "disc").unwrap();
        h.state_mut().set_selection(&[disc]);
        h.run_steps(2);
        assert!(h.state().ed.drag_preview.is_none());
        let rect = h.state().ws.canvas_rect;
        // (Off the middle of the disc, where the square over it is.)
        let was = shape_bounds(&h.state().ed.doc.shapes[disc]);
        let from = h
            .state()
            .ws
            .view
            .to_screen(rect, was.center() - P::new(60.0, 0.0));
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        let replans = h.state().ed.replans;
        let mut cached = None;
        for k in 1..=4 {
            h.hover_at(from + Vec2::new(k as f32 * 20.0, 0.0));
            h.run_steps(1);
            let s = h.state();
            let (preview, key) = s.canvas_plan();
            assert_ne!(key, s.ed.replans);
            assert_eq!(s.ed.replans, replans);
            let ptr = preview.blocks.as_ptr();
            assert_eq!(*cached.get_or_insert(ptr), ptr);
            let (moving, _) = s.moving_blocks().unwrap();
            for (k, shapes) in preview.block_shapes.iter().enumerate() {
                assert_eq!(moving[k], shapes.contains(&disc));
            }
        }
        // An Option-drag leaves the original in place, and the player
        // always draws the actual plan. Neither discards the cached fills.
        h.state_mut().ws.drag.as_mut().unwrap().copy = true;
        assert_eq!(h.state().canvas_plan().1, replans);
        h.state_mut().ws.drag.as_mut().unwrap().copy = false;
        h.state_mut().player = Some(1);
        assert_eq!(h.state().canvas_plan().1, replans);
        h.state_mut().player = None;
        assert_eq!(h.state().canvas_plan().0.blocks.as_ptr(), cached.unwrap());
        // Where the disc was, however far it has gone.
        let c = was.center() - P::new(55.0, 0.0);
        assert!(sewn_near(h.state().canvas_plan().0, 0, c, 28.0) > 5);
        assert_eq!(sewn_near(&h.state().ed.design, 0, c, 28.0), 0);
        assert!(shape_bounds(&h.state().ed.doc.shapes[disc]).min.x > was.min.x + 10.0);
        // Dropped, and planned in the same frame: the stitches are whole
        // again, and the backing is gone with the hole.
        h.drop_at(from + Vec2::new(80.0, 0.0));
        h.run_steps(2);
        assert!(h.state().ed.replans > replans);
        assert!(sewn_near(&h.state().ed.design, 0, c, 28.0) > 5);
        let landed = shape_bounds(&h.state().ed.doc.shapes[disc]).center();
        assert_eq!(sewn_near(&h.state().ed.design, 0, landed, 28.0), 0);
        assert!(h.state().ed.drag_preview.is_none());

        // A plan that's the worker's: backed until it arrives.
        h.state_mut().ed.planner.slow = true;
        let from = h.state().ws.view.to_screen(
            rect,
            shape_bounds(&h.state().ed.doc.shapes[disc]).center() - P::new(0.0, 60.0),
        );
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(from + Vec2::new(0.0, k as f32 * 10.0));
            h.run_steps(1);
            assert_ne!(h.state().canvas_plan().1, h.state().ed.replans);
            assert!(sewn_near(h.state().canvas_plan().0, 0, landed, 28.0) > 5);
        }
        assert_ne!(h.state().canvas_plan().1, h.state().ed.replans);
        let preview = h.state().canvas_plan().0.blocks.as_ptr();
        h.drop_at(from + Vec2::new(0.0, 40.0));
        h.run_steps(1);
        assert!(
            h.state().canvas_plan().1 != h.state().ed.replans,
            "still backed while the plan is out"
        );
        assert_eq!(h.state().canvas_plan().0.blocks.as_ptr(), preview);
        let at = shape_bounds(&h.state().ed.doc.shapes[disc]).center();
        assert!(sewn_near(h.state().canvas_plan().0, disc, at, 70.0) > 5);
        for _ in 0..400 {
            h.run_steps(1);
            if !h.state().ed.planner.pending && !h.state().ed.dirty {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.run_steps(1);
        assert!(h.state().ed.drag_preview.is_none());
    }
}
