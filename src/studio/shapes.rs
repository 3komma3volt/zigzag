//! The Shape tools: see `zigzag::editor::tools::shapes`. What's here is
//! the window for typing a shape's exact size, the arrow keys that add
//! sides or points while dragging, and the tools' tests.

use crate::app::Studio;
use crate::theme::space;
use eframe::egui::{self, Color32, Key, Vec2};
use zigzag::i18n::tr;

pub use zigzag::editor::tools::shapes::*;

impl Studio {
    /// Up/Down while dragging a polygon or star: more or fewer sides or
    /// points. Runs before the nudge shortcuts, which would otherwise move
    /// the selection.
    pub fn shape_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.ws.tool != crate::app::Tool::Shape || self.ws.shapes.drag.is_none() {
            return false;
        }
        let step = ctx.input_mut(|i| {
            let mut n = 0i32;
            for m in [egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::ALT] {
                n += i.count_and_consume_key(m, Key::ArrowUp) as i32;
                n -= i.count_and_consume_key(m, Key::ArrowDown) as i32;
            }
            n
        });
        self.ws.shape_step(step)
    }

    /// The window for typing a shape's exact size.
    pub fn shape_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.ws.shapes.dialog else {
            return;
        };
        let mut open = true;
        let (mut ok, mut cancel) = (false, false);
        let window = egui::Window::new(tr(d.kind.name()))
            .id(egui::Id::unique("shape-size-window"))
            .title_frame(crate::theme::title_frame(ctx))
            .open(&mut open)
            .resizable(false)
            .collapsible(false);
        crate::dialog::opens(window, ctx, egui::Align2::CENTER_CENTER, Vec2::new(0.0, -60.0))
            .show(ctx, |ui| {
                let num = |ui: &mut egui::Ui, v: &mut f64, label: &str, suffix: &str| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [72.0, 20.0],
                            // (Shortened, if a translation is wider than
                            // the column, and shown whole on hover.)
                            egui::Label::new(
                                egui::RichText::new(label)
                                    .color(crate::theme::pal_ui(ui).secondary),
                            )
                            .truncate(),
                        );
                        let r = ui.add(if suffix == "°" {
                            egui::DragValue::new(v)
                                .range(0.0..=400.0)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .suffix(suffix)
                        } else {
                            crate::units::drag_mm(v, 0.0..=400.0, 0.1)
                        });
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label)
                        });
                    });
                };
                match d.kind {
                    ShapeKind::Rect | ShapeKind::Ellipse => {
                        num(ui, &mut d.a, tr("Width"), " mm");
                        num(ui, &mut d.b, tr("Height"), " mm");
                    }
                    ShapeKind::Polygon | ShapeKind::Star => num(ui, &mut d.a, tr("Radius"), " mm"),
                    ShapeKind::Line => {
                        num(ui, &mut d.a, tr("Length"), " mm");
                        num(ui, &mut d.b, tr("Angle"), "°");
                    }
                }
                ui.add_space(space::S);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let accent = crate::theme::pal_ui(ui).accent;
                        ok = ui
                            .add(
                                egui::Button::new(egui::RichText::new(tr("OK")).color(Color32::WHITE))
                                    .fill(accent),
                            )
                            .clicked()
                            || ui.input(|i| i.key_pressed(Key::Enter));
                        cancel = ui.button(tr("Cancel")).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape));
                    },
                );
            });
        self.ws.shapes.dialog = Some(d);
        if ok {
            self.ws.shapes.dialog = None;
            if d.a > 0.05 && (d.b > 0.05 || !matches!(d.kind, ShapeKind::Rect | ShapeKind::Ellipse))
            {
                if matches!(d.kind, ShapeKind::Rect | ShapeKind::Ellipse) {
                    self.ws.shapes.last = (d.a, d.b);
                } else if matches!(d.kind, ShapeKind::Polygon | ShapeKind::Star) {
                    self.ws.shapes.last = (d.a * 2.0, d.a * 2.0);
                }
                let kind = self.ws.shapes.kind;
                self.ws.shapes.kind = d.kind;
                let path = self.ws.shapes.build_exact(&d);
                self.ws.add_shape(&mut self.ed, &path);
                self.ws.shapes.kind = kind;
            }
        } else if cancel || !open {
            self.ws.shapes.dialog = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Vec2};
    use zigzag::params::Kind;
    use crate::app::{Tool, shape_bounds};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn studio() -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h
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

    #[test]
    fn m_draws_rectangles_and_l_ellipses() {
        let mut h = studio();
        // Exact sizes: no smart guides pulling the corners.
        h.state_mut().prefs.smart_guides = false;
        h.key_press(Key::M);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Shape);
        assert_eq!(h.state().ws.shapes.kind, ShapeKind::Rect);
        let c = h.state().ws.canvas_rect.center();
        let s = h.state().ws.view.scale; // px per mm
        drag(&mut h, c, c + Vec2::new(30.0 * s, 20.0 * s));
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let b = shape_bounds(&h.state().ed.doc.shapes[0]);
        assert!(
            (b.width() - 300.0).abs() < 2.0 && (b.height() - 200.0).abs() < 2.0,
            "{b:?}"
        );
        assert_eq!(h.state().ed.doc.shapes[0].params.kind, Some(Kind::Fill));

        // Ellipse from the center with Option, made round with Shift.
        h.key_press(Key::L);
        h.run_steps(1);
        assert_eq!(h.state().ws.shapes.kind, ShapeKind::Ellipse);
        h.event(egui::Event::ModifiersChanged(
            egui::Modifiers::ALT | egui::Modifiers::SHIFT,
        ));
        drag(&mut h, c, c + Vec2::new(10.0 * s, 4.0 * s));
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(1);
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
        let b = shape_bounds(&h.state().ed.doc.shapes[1]);
        assert!(
            (b.width() - 200.0).abs() < 2.0 && (b.height() - 200.0).abs() < 2.0,
            "{b:?}"
        );
        let mid = h.state().ws.view.to_design(h.state().ws.canvas_rect, c);
        assert!(
            (b.center() - mid).len() < 1.0,
            "centered where the drag began"
        );
    }

    #[test]
    fn a_click_asks_for_the_size() {
        let mut h = studio();
        h.state_mut().set_tool(Tool::Shape);
        h.state_mut().ws.shapes.kind = ShapeKind::Star;
        h.run_steps(1);
        let c = h.state().ws.canvas_rect.center();
        h.hover_at(c);
        h.run_steps(1);
        h.drag_at(c);
        h.run_steps(1);
        h.drop_at(c);
        h.run_steps(2);
        assert!(h.state().ws.shapes.dialog.is_some());
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let b = shape_bounds(&h.state().ed.doc.shapes[0]);
        assert!(b.height() > 150.0, "a 20 mm star: {b:?}");
    }

    #[test]
    fn arrows_while_dragging_add_points_and_release_keeps_shift() {
        let mut h = studio();
        h.state_mut().set_tool(Tool::Shape);
        h.state_mut().ws.shapes.kind = ShapeKind::Star;
        h.run_steps(1);
        let c = h.state().ws.canvas_rect.center();
        let s = h.state().ws.view.scale;
        let mid = h.state().ws.view.to_design(h.state().ws.canvas_rect, c);
        h.hover_at(c);
        h.run_steps(1);
        h.drag_at(c);
        h.run_steps(1);
        h.hover_at(c + Vec2::new(10.0 * s, 3.0 * s));
        h.run_steps(1);
        h.key_press(Key::ArrowUp);
        h.run_steps(1);
        h.key_press(Key::ArrowUp);
        h.run_steps(1);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
        h.hover_at(c + Vec2::new(10.0 * s, 4.0 * s));
        h.run_steps(1);
        // Shift let go in the same instant as the mouse.
        h.drop_at(c + Vec2::new(10.0 * s, 4.0 * s));
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run_steps(3);
        assert_eq!(h.state().ws.shapes.points, 7);
        assert_eq!(h.state().ed.doc.shapes.len(), 1, "the star, nothing nudged");
        let b = shape_bounds(&h.state().ed.doc.shapes[0]);
        // Upright: the top point straight above the center.
        assert!((mid.y - b.min.y - (10.77f64 * 10.0)).abs() < 3.0, "{b:?}");
        assert!(((b.min.x + b.max.x) / 2.0 - mid.x).abs() < 1.0, "{b:?}");
    }
}
