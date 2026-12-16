//! The Lasso (Q): draw a loop, and what it goes round is selected. After
//! VectorCraft's (and Illustrator's), where it selects anchor points:
//!
//! The tool's code is the editor's (`zigzag::editor::tools::lasso`);
//! what's here is its keys, the studio's calls into it, and its tests through the window.
//!
//! - A point is caught when it's inside the loop (which closes straight
//!   back to where it began); an object when any of its points is.
//! - A plain loop selects what it catches and lets go of the rest; Shift
//!   adds to the selection; Alt takes away from it. A click that isn't a
//!   loop deselects everything (with Shift or Alt, nothing).
//! - One object caught in part is selected with just those points
//!   selected, for Direct Selection (A) to move: the points stay selected
//!   going between the two tools. Points are selected in one object at a
//!   time here, so several objects caught are selected whole.
//!
//! Locked and hidden objects aren't caught, nor anything outside the
//! group that's been entered.

use crate::app::{Studio, Tool};
use eframe::egui::{self};
#[allow(unused_imports)]
pub use zigzag::editor::tools::lasso::*;

impl Studio {
    /// Escape while a loop is being drawn calls it off.
    pub fn lasso_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.ws.tool != Tool::Lasso || self.ws.view_tools.lasso.is_empty() {
            return false;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.ws.view_tools.lasso.clear();
            return true;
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
    use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
    #[allow(unused_imports)]
    use zigzag::bezier::AnchorRef;
    #[allow(unused_imports)]
    use zigzag::geom::{FillRule, P, point_inside};
    #[allow(unused_imports)]
    use zigzag::svg::Geometry;
    use crate::app::shape_bounds;
    use egui::{Key, Vec2};
    use egui_kittest::Harness;

    fn studio() -> Harness<'static, Studio> {
        let path =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(path), None),
            );
        h.run_steps(3);
        h.key_press(Key::Q);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Lasso);
        assert_eq!(h.state().ws.view_tools.direct_slot, Tool::Lasso);
        h
    }

    fn named(h: &Harness<'_, Studio>, name: &str) -> usize {
        h.state()
            .ed.doc
            .shapes
            .iter()
            .position(|s| s.label.contains(name))
            .unwrap_or_else(|| panic!("no {name}"))
    }

    /// Draw a loop round the box from `lo` to `hi` (design units).
    fn lasso(h: &mut Harness<'_, Studio>, lo: P, hi: P) {
        let to = |h: &Harness<'_, Studio>, p: P| {
            let s = h.state();
            s.ws.view.to_screen(s.ws.canvas_rect, p)
        };
        let corners = [
            lo,
            P::new(hi.x, lo.y),
            hi,
            P::new(lo.x, hi.y),
            P::new(lo.x, lo.y + (hi.y - lo.y) * 0.1),
        ];
        let start = to(h, corners[0]);
        h.hover_at(start);
        h.run_steps(1);
        h.drag_at(start);
        h.run_steps(1);
        for w in corners.windows(2) {
            for k in 1..=4 {
                let p = w[0].lerp(w[1], k as f64 / 4.0);
                let at = to(h, p);
                h.hover_at(at);
                h.run_steps(1);
            }
        }
        let end = to(h, corners[4]);
        h.drop_at(end);
        h.run_steps(2);
    }

    fn with_mods(
        h: &mut Harness<'_, Studio>,
        m: egui::Modifiers,
        f: impl FnOnce(&mut Harness<'_, Studio>),
    ) {
        h.event(egui::Event::ModifiersChanged(m));
        h.run_steps(1);
        f(h);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
    }

    /// The box of object `i`, grown by `by` units all round.
    fn around(h: &Harness<'_, Studio>, i: usize, by: f64) -> (P, P) {
        let b = shape_bounds(&h.state().ed.doc.shapes[i]);
        (
            P::new(b.min.x - by, b.min.y - by),
            P::new(b.max.x + by, b.max.y + by),
        )
    }

    #[test]
    fn a_loop_selects_what_it_goes_round() {
        let mut h = studio();
        let (sun, swoosh) = (named(&h, "sun"), named(&h, "swoosh"));
        // Round the sun: the sun, whole (every point of it), and nothing
        // of the disc it sits on, whose points are out at its edge.
        let (lo, hi) = around(&h, sun, 8.0);
        lasso(&mut h, lo, hi);
        assert_eq!(h.state().sel_indices(), vec![sun]);
        assert!(h.state().ws.path_edit.selected.is_empty(), "whole");
        assert!(h.state().ws.view_tools.lasso.is_empty());
        assert_eq!(h.state().ws.tool, Tool::Lasso, "the tool stays");
        // Shift, round the swoosh's first point: the swoosh as well (and
        // with two objects selected, each of them whole).
        let end = h.state().ed.doc.edit_path(swoosh).unwrap()[0].anchors[0].p;
        let (lo, hi) = (
            P::new(end.x - 5.0, end.y - 5.0),
            P::new(end.x + 5.0, end.y + 5.0),
        );
        with_mods(&mut h, egui::Modifiers::SHIFT, |h| lasso(h, lo, hi));
        let sel = h.state().sel_indices();
        assert_eq!(sel.len(), 2, "{sel:?}");
        assert!(sel.contains(&sun) && sel.contains(&swoosh));
        assert_eq!(sel[0], sun, "what was selected first still is");
        assert!(h.state().ws.path_edit.selected.is_empty());
        // Alt, round the sun: the swoosh is left.
        let (lo, hi) = around(&h, sun, 8.0);
        with_mods(&mut h, egui::Modifiers::ALT, |h| lasso(h, lo, hi));
        assert_eq!(h.state().sel_indices(), vec![swoosh]);
        // A plain loop round nothing lets go of everything.
        let b = shape_bounds(&h.state().ed.doc.shapes[named(&h, "disc")]);
        let off = P::new(b.max.x + 30.0, b.max.y + 30.0);
        lasso(&mut h, off, P::new(off.x + 40.0, off.y + 40.0));
        assert!(h.state().sel_indices().is_empty());
    }

    #[test]
    fn part_of_one_object_is_its_points_and_they_carry_to_direct_selection() {
        let mut h = studio();
        let sun = named(&h, "sun");
        let path = h.state().ed.doc.edit_path(sun).unwrap();
        let total: usize = path.iter().map(|sp| sp.anchors.len()).sum();
        assert!(total >= 3, "a round shape has points all round: {total}");
        // The topmost point of the sun, in a small loop of its own.
        let top = path
            .iter()
            .flat_map(|sp| sp.anchors.iter().map(|a| a.p))
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap();
        let caught: Vec<AnchorRef> = path
            .iter()
            .enumerate()
            .flat_map(|(s, sp)| {
                sp.anchors
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.p.dist(top) < 6.0)
                    .map(move |(k, _)| (s, k))
            })
            .collect();
        assert!(!caught.is_empty() && caught.len() < total);
        let (lo, hi) = (
            P::new(top.x - 6.0, top.y - 6.0),
            P::new(top.x + 6.0, top.y + 6.0),
        );
        lasso(&mut h, lo, hi);
        assert_eq!(h.state().sel_indices(), vec![sun]);
        let mut got = h.state().ws.path_edit.selected.clone();
        got.sort_unstable();
        assert_eq!(got, caught);
        // To Direct Selection and back: still selected.
        h.key_press(Key::A);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Direct);
        assert_eq!(h.state().ws.path_edit.selected.len(), caught.len());
        h.key_press(Key::Q);
        h.run_steps(2);
        assert_eq!(h.state().ws.path_edit.selected.len(), caught.len());
        // Shift, round the whole sun: all of it, so it's whole again.
        let (lo, hi) = around(&h, sun, 8.0);
        with_mods(&mut h, egui::Modifiers::SHIFT, |h| lasso(h, lo, hi));
        assert_eq!(h.state().sel_indices(), vec![sun]);
        assert!(h.state().ws.path_edit.selected.is_empty());
        // Alt, round that top point: every point but it.
        let (lo, hi) = (
            P::new(top.x - 6.0, top.y - 6.0),
            P::new(top.x + 6.0, top.y + 6.0),
        );
        with_mods(&mut h, egui::Modifiers::ALT, |h| lasso(h, lo, hi));
        assert_eq!(h.state().sel_indices(), vec![sun]);
        assert_eq!(h.state().ws.path_edit.selected.len(), total - caught.len());
        // No selecting is an edit.
        assert!(h.state().ed.undo.is_empty());
    }

    #[test]
    fn a_click_lets_go_and_locked_objects_are_not_caught() {
        let mut h = studio();
        let (sun, disc) = (named(&h, "sun"), named(&h, "disc"));
        h.state_mut().set_selection(&[sun]);
        h.run_steps(1);
        // Shift-click: nothing changes. A plain click: nothing selected.
        let at = h.state().ws.canvas_rect.left_top() + Vec2::new(8.0, 80.0);
        let click = |h: &mut Harness<'_, Studio>| {
            h.hover_at(at);
            h.run_steps(1);
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
            h.run_steps(2);
        };
        with_mods(&mut h, egui::Modifiers::SHIFT, |h| click(h));
        assert_eq!(h.state().sel_indices(), vec![sun]);
        click(&mut h);
        assert!(h.state().sel_indices().is_empty());
        // Everything, in one loop: but not the sun once it's locked.
        h.state_mut().ed.doc.shapes[sun].params.lock = Some(true);
        h.run_steps(1);
        let (lo, hi) = around(&h, disc, 12.0);
        lasso(&mut h, lo, hi);
        let sel = h.state().sel_indices();
        assert!(sel.contains(&disc) && !sel.contains(&sun), "{sel:?}");
        // Escape part way round calls the loop off.
        let before = h.state().sel_indices();
        let c = h.state().ws.canvas_rect.center();
        h.hover_at(c);
        h.run_steps(1);
        h.drag_at(c);
        h.run_steps(1);
        h.hover_at(c + Vec2::new(40.0, 0.0));
        h.run_steps(1);
        h.hover_at(c + Vec2::new(40.0, 40.0));
        h.run_steps(1);
        assert!(h.state().ws.view_tools.lasso.len() >= 2);
        h.key_press(Key::Escape);
        h.run_steps(1);
        assert!(h.state().ws.view_tools.lasso.is_empty());
        assert_eq!(
            h.state().ws.tool,
            Tool::Lasso,
            "Escape took the loop, not the tool"
        );
        h.drop_at(c + Vec2::new(40.0, 40.0));
        h.run_steps(2);
        assert_eq!(h.state().sel_indices(), before);
    }

    #[test]
    fn delete_takes_just_the_lassoed_points_in_one_edit() {
        use crate::commands::Action;
        for (tool, key) in [
            (Tool::Lasso, Some(Key::Backspace)),
            (Tool::Lasso, Some(Key::Delete)),
            (Tool::Lasso, None),
            (Tool::Direct, None),
            (Tool::Direct, Some(Key::K)),
        ] {
            let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60">
                <path fill="none" stroke="#123456" d="M5 35 Q10 5 15 20 T25 20 T35 20 T45 20 T55 35"/>
            </svg>"##;
            let doc = zigzag::document::Document::from_svg(svg, "spline", None).unwrap();
            let mut h = Harness::builder()
                .with_size(Vec2::new(1400.0, 1000.0))
                .build_ui_state(
                    |ui, s: &mut Studio| s.frame(ui),
                    Studio::with_file(None, None),
                );
            h.state_mut().set_document(doc);
            h.state_mut().set_tool(Tool::Lasso);
            h.run_steps(3);
            let points = |h: &Harness<'_, Studio>| {
                h.state().ed.doc.edit_path(0).unwrap()[0].anchors.iter().map(|a| a.p).collect::<Vec<_>>()
            };
            let before = points(&h);
            assert_eq!(before.len(), 6);
            let pad = P::new(20.0, 20.0);
            lasso(&mut h, before[2] - pad, before[3] + pad);
            assert_eq!(h.state().ws.path_edit.selected, [(0, 2), (0, 3)]);
            h.state_mut().set_tool(tool);
            match key {
                Some(Key::K) => {
                    let id = crate::shortcuts::Target::Action(Action::Delete).id();
                    h.state_mut().prefs.shortcuts.insert(id, "Alt+Shift+K".into());
                    h.key_press(Key::Backspace);
                    h.run_steps(2);
                    assert_eq!(points(&h), before);
                    h.key_press_modifiers(egui::Modifiers::ALT | egui::Modifiers::SHIFT, Key::K);
                }
                Some(key) => h.key_press(key),
                None => h.state_mut().run_action(Action::Delete),
            }
            h.run_steps(2);
            assert_eq!(h.state().ed.doc.shapes.len(), 1, "{tool:?} {key:?}");
            assert_eq!(points(&h), [before[0], before[1], before[4], before[5]]);
            assert_eq!(h.state().ed.undo.len(), 1);
            h.state_mut().run_action(Action::Undo);
            h.run_steps(2);
            assert_eq!(points(&h), before);
        }
    }

    #[test]
    fn a_partial_delete_cannot_collapse_the_whole_shape() {
        let mut h = studio();
        let sun = named(&h, "sun");
        let path = h.state().ed.doc.edit_path(sun).unwrap();
        let top = path[0].anchors.iter().min_by(|a, b| a.p.y.total_cmp(&b.p.y)).unwrap().p;
        let (lo, hi) = around(&h, sun, 8.0);
        lasso(&mut h, lo, hi);
        let pad = P::new(6.0, 6.0);
        with_mods(&mut h, egui::Modifiers::ALT, |h| lasso(h, top - pad, top + pad));
        assert_eq!(h.state().ws.path_edit.selected.len(), 3);
        h.key_press(Key::Delete);
        h.run_steps(2);
        assert!(h.state().ed.undo.is_empty());
        assert_eq!(h.state().ws.path_edit.selected.len(), 3);
        // An explicit whole-object selection still deletes the object.
        lasso(&mut h, lo, hi);
        assert!(h.state().ws.path_edit.selected.is_empty());
        h.key_press(Key::Delete);
        h.run_steps(2);
        assert!(!h.state().ed.doc.shapes.iter().any(|s| s.label.contains("sun")));
        assert_eq!(h.state().ed.undo.len(), 1);
    }

    #[test]
    fn a_shape_with_an_outline_is_caught_as_one_object() {
        // A filled square with a stroke: two objects of one element.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><rect id="box" x="15" y="15" width="30" height="30" fill="#c00" stroke="#000" stroke-width="1"/></svg>"##;
        let file = std::env::temp_dir().join(format!("zigzag-lasso-{}.svg", std::process::id()));
        std::fs::write(&file, svg).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(file.clone()), None),
            );
        h.run_steps(3);
        let _ = std::fs::remove_file(&file);
        assert_eq!(h.state().ed.doc.shapes.len(), 2, "the fill and its outline");
        let fill = h
            .state()
            .ed.doc
            .shapes
            .iter()
            .position(|s| s.part == zigzag::svg::Part::Fill)
            .unwrap();
        h.state_mut().set_tool(Tool::Lasso);
        h.run_steps(1);
        // Round one corner: that corner of the shape, selected as a point.
        let corner = h.state().ed.doc.edit_path(fill).unwrap()[0].anchors[0].p;
        lasso(
            &mut h,
            P::new(corner.x - 20.0, corner.y - 20.0),
            P::new(corner.x + 20.0, corner.y + 20.0),
        );
        assert_eq!(h.state().sel_indices(), vec![fill]);
        assert_eq!(h.state().ws.path_edit.selected.len(), 1);
    }

    #[test]
    fn deleting_one_point_preserves_unselected_bezier_loop() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60">
          <path fill="red" fill-rule="evenodd" d="M5 5 L25 8 L55 5 L55 55 L5 55 Z
             M15 30 C15 15 45 15 45 30 C45 45 15 45 15 30 Z"/></svg>"##;
        let doc = zigzag::document::Document::from_svg(svg, "lens", None).unwrap();
        let mut h = studio();
        h.state_mut().set_document(doc);
        h.state_mut().set_tool(Tool::Lasso);
        h.run_steps(5);
        let before = h.state().ed.doc.edit_path(0).unwrap();
        let counts =
            |p: &zigzag::bezier::BezPath| p.iter().map(|s| s.anchors.len()).collect::<Vec<_>>();
        assert_eq!(counts(&before), vec![5, 2]);
        let p = before[0].anchors[1].p;
        let pad = P::new(15., 15.);
        lasso(&mut h, p - pad, p + pad);
        assert_eq!(h.state().ws.path_edit.selected, [(0, 1)]);
        h.key_press(Key::Delete);
        h.run_steps(3);
        let after = h.state().ed.doc.edit_path(0).unwrap();
        assert_eq!(
            counts(&after),
            vec![4, 2],
            "untouched inner contour should remain"
        );
        assert_eq!(after[1], before[1]);
        let xml = h.state().ed.doc.to_svg().unwrap();
        let saved = zigzag::document::Document::from_svg(&xml, "lens", None).unwrap();
        assert_eq!(counts(&saved.edit_path(0).unwrap()), vec![4, 2]);
    }
}
