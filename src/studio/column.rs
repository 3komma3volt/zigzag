//! The Satin Column tool: see `zigzag::editor::tools::column`. What's
//! here are its keys (Enter and Escape end the column, Backspace takes a
//! point back) and its tests.

use crate::app::{Studio, Tool};
use eframe::egui::{self, Key};

impl Studio {
    /// Whether a right-click on the canvas is the Satin Column tool's.
    pub(crate) fn column_right_click(&self) -> bool {
        self.ws.column_right_click()
    }

    /// Enter and Escape end the column being drawn, keeping it; Backspace
    /// takes back its last point.
    pub fn column_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.ws.tool != Tool::Column || ctx.egui_wants_keyboard_input() || self.ws.column.pts.is_empty() {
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
            self.ws.column_back();
        }
        end || back
    }

    /// End the column being drawn (see `Workspace::finish_column`).
    pub fn finish_column(&mut self) {
        self.ws.finish_column(&mut self.ed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;
    use zigzag::geom::P;
    use egui::Vec2;
    use egui_kittest::Harness;
    use zigzag::params::Kind;

    /// The tool in hand, with Wilcom's clicks or Embrilliance's.
    fn studio_with(wilcom: bool) -> Harness<'static, Studio> {
        let mut h = studio();
        h.state_mut().ws.wilcom_clicks = wilcom;
        h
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
        assert_eq!(h.state().ws.tool, Tool::Column);
        assert_eq!(h.state().ws.view_tools.pen_slot, Tool::Column);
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
        let c = h.state().ws.canvas_rect.center();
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
        assert_eq!(h.state().ws.column.pts.len(), 6);
        assert!(h.state().ed.doc.shapes.is_empty(), "the tool's, until it's ended");
        h.key_press(Key::Enter);
        h.run_steps(3);
        let s = h.state();
        assert!(s.ws.column.pts.is_empty());
        assert_eq!(s.ed.doc.shapes.len(), 1);
        assert_eq!(s.ed.undo.len(), 1, "one step");
        assert_eq!(s.sel_indices(), vec![0]);
        let shape = &s.ed.doc.shapes[0];
        assert_eq!(shape.params.kind, Some(Kind::Satin));
        assert_eq!(shape.params.rails, Some((1, 2)));
        // Two rails through the points clicked, and the middle pair's rung.
        let path = s.ed.doc.edit_path(0).unwrap();
        assert_eq!(path.len(), 3);
        for (k, rail) in path[..2].iter().enumerate() {
            for (a, pair) in rail.anchors.iter().zip(&at) {
                let on = s.ws.view.to_screen(s.ws.canvas_rect, a.p);
                assert!((on - pair[k]).length() < 1.0, "rail {k}");
            }
        }
        // It sews, as one column, each stitch about as long as it's wide
        // and leaning as the pairs do.
        let info = s.satin_info_shown(0).expect("a satin with rails to show");
        assert_eq!(info.rails.len(), 1);
        assert!(s.ed.design.stitch_count() > 30, "{} stitches", s.ed.design.stitch_count());
        assert!(s.ws.status.contains('3'), "{}", s.ws.status);
    }

    #[test]
    fn shift_squares_a_point_to_its_partner_or_on_down_its_edge() {
        let mut h = studio();
        let c = h.state().ws.canvas_rect.center();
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
        let pts: Vec<P> = h.state().ws.column.pts.iter().map(|p| p.0).collect();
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
            .ws
            .column
            .pts
            .iter()
            .map(|p| s.ws.view.to_screen(s.ws.canvas_rect, p.0))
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
        assert_eq!(h.state().ws.column.pts.len(), 2);
        // One pair isn't a column.
        h.key_press(Key::Enter);
        h.run_steps(2);
        assert!(h.state().ed.doc.shapes.is_empty());
        assert!(h.state().ws.column.pts.is_empty());
        assert!(h.state().ed.undo.is_empty());
        // Two pairs and a point over: the point is left out. Another tool
        // ends it too.
        for p in [at[0][0], at[0][1], at[1][0], at[1][1], at[2][0]] {
            click(&mut h, p);
        }
        h.key_press(Key::V);
        h.run_steps(3);
        let s = h.state();
        assert_eq!(s.ws.tool, Tool::Select);
        assert_eq!(s.ed.doc.shapes.len(), 1);
        assert_eq!(s.ed.doc.edit_path(0).unwrap().len(), 2, "two rails, no rung between two pairs");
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
        let corners: Vec<bool> = s.ws.column.pts.iter().map(|p| p.1).collect();
        assert_eq!(corners, [true, false, true, false, true, false]);
        assert!(!egui::Popup::is_any_open(&h.ctx), "a point, not the canvas's menu");
        assert!(s.ed.doc.shapes.is_empty());
        // A right-click on a corner: a curve point. Again: still one.
        for _ in 0..2 {
            right_click(&mut h, at[1][0]);
            assert!(!h.state().ws.column.pts[2].1);
        }
        assert_eq!(h.state().ws.column.pts.len(), 6);
        // Alt-click it: a corner again. An Alt-click off the points is a
        // curve point, for a mouse with one button.
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
        h.run_steps(1);
        click(&mut h, at[1][0]);
        assert!(h.state().ws.column.pts[2].1);
        let further = at[2].map(|p| p + Vec2::new(120.0, 0.0));
        click(&mut h, further[0]);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
        click(&mut h, further[1]);
        let kinds: Vec<bool> = h.state().ws.column.pts[6..].iter().map(|p| p.1).collect();
        assert_eq!(kinds, [false, true]);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let path = h.state().ed.doc.edit_path(0).unwrap();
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
        let corners: Vec<bool> = h.state().ws.column.pts.iter().map(|p| p.1).collect();
        assert_eq!(corners, [false, true, false, true, false, true]);
        // A right-click ends it, wherever it is: no point there, no menu.
        right_click(&mut h, at[2][0] + Vec2::new(100.0, 0.0));
        let s = h.state();
        assert!(s.ws.column.pts.is_empty());
        assert_eq!(s.ed.doc.shapes.len(), 1);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        let path = s.ed.doc.edit_path(0).unwrap();
        assert_eq!(path[0].anchors.len(), 3);
        assert!(path[0].anchors[1].is_smooth(), "a curve");
        assert!(!path[1].anchors[1].has_handles(), "the other edge's corner");
        // With no column begun, the right button is the canvas's menu.
        right_click(&mut h, at[0][0] + Vec2::new(0.0, -200.0));
        assert!(h.state().ws.column.pts.is_empty());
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
            assert_eq!(s.ws.column.pts.len(), 6, "moved, not added");
            let on = s.ws.view.to_screen(s.ws.canvas_rect, s.ws.column.pts[2].0);
            assert!((on - to).length() < 1.5);
            assert_eq!(s.ws.column.pts[2].1, wilcom, "still what it was clicked as");
            // Alt-click it: the other kind.
            h.run_steps(30);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
            h.run_steps(1);
            click(&mut h, to);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
            assert_eq!(h.state().ws.column.pts[2].1, !wilcom);
            assert_eq!(h.state().ws.column.pts.len(), 6);
        }
    }
}
