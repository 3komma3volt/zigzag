//! The Rotate tool (Shift+R), after VectorCraft's
//! `tools/src/xform/transform.rs` (`TransformKind::Rotate`; MIT OR
//! Apache-2.0). The selection turns about a reference point, drawn as a
//! small target: its center, until a click places it somewhere else,
//! snapped to the nearest anchor or center (labelled while hovering). A
//! placed point belongs to the selection it was placed for, and goes when
//! the selection changes. A drag from anywhere turns the selection about
//! the point, the stitches following and the angle beside the pointer
//! (Shift: 45° steps; Option held at release leaves the original and adds
//! a turned copy). Option-click places the point and opens the Rotate
//! dialog for an exact angle; so does a double-click, Return opens it
//! about the point as it is, and a double-click on the tool's button or
//! Object › Rotate… opens it too.
//!
//! The tool's code is the editor's (`zigzag::editor::tools::rotate`);
//! what's here is its keys and its window for an exact angle (egui's), the studio's calls into it, and its tests through the window.
//!
//! The dialog is VectorCraft's (`ui-egui/src/dialogs/transform.rs`, the
//! `"rotate"` case), drawn with the studio's own dialog parts: the Angle
//! field (which has the keyboard as it opens: type, Return) with a
//! button for a quarter turn either way beside it (ours), then Copy
//! and Preview as checkboxes, then Cancel and OK. Its Transform Objects
//! and Transform Patterns checkboxes are left out: there are no pattern
//! fills here for them to choose between. The tool's icon is
//! VectorCraft's too, and so are the target (a circle and a crosshair)
//! and the dashed line out to the pointer while turning.
//!
//! Where this differs from VectorCraft's: the document is the SVG, so a
//! turn is written into it through `transform_selected` (one undo step,
//! and nothing about the tool is kept in the file); the gesture is the
//! one the selection box's rotate corner makes ([`Studio::begin_rotate`]),
//! so it turns in whole degrees, clockwise for a positive angle as the
//! Transform panel's does, and ⌘D repeats it, about the same point, copy
//! and all, which is how a ring of copies is made; and with nothing
//! selected a click selects what's under the pointer, as the Fill Angle
//! tool does.

use crate::app::Studio;
use eframe::egui::{self, Key};
use zigzag::geom::{P, rotate_about};
use zigzag::i18n::tr;
#[allow(unused_imports)]
pub use zigzag::editor::tools::rotate::*;

impl Studio {
    /// The Rotate tool's keys: Return opens the window for an exact angle,
    /// Escape calls off a turn under way. True if one was taken.
    pub fn rotate_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.ws.tool != crate::app::Tool::Rotate || ctx.egui_wants_keyboard_input() {
            return false;
        }
        if self.ws.drag.is_some() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                // (The document as it was; a plan split to show the turn
                // is made again.)
                self.ws.cancel_drag(&mut self.ed);
                return true;
            }
            return false;
        }
        if self.rotate_reference().is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter))
        {
            self.open_rotate_dialog(None);
            return true;
        }
        false
    }

    /// The Rotate dialog, laid out as VectorCraft's: the angle, Copy and
    /// Preview, then Cancel and OK.
    pub fn rotate_window(&mut self, ctx: &egui::Context) {
        // A point placed by hand goes when the selection it was placed
        // for does.
        if let Some((_, of)) = &self.ws.view_tools.rotate.origin
            && *of != self.rotate_subject()
        {
            self.ws.view_tools.rotate.origin = None;
        }
        if self.ws.view_tools.rotate.dialog.is_none() {
            return;
        }
        if self.sel_indices().is_empty() {
            self.close_rotate_dialog();
            return;
        }
        let Some(mut d) = self.ws.view_tools.rotate.dialog.take() else {
            return;
        };
        let (mut ok, mut cancel) = (false, false);
        // Modal, like the other dialogs that preview into the document:
        // nothing else may edit it until OK or Cancel. No dimming, and
        // near the top: the preview is the point.
        use crate::dialog;
        let id = egui::Id::unique("rotate-dialog");
        dialog::show(ctx, id, dialog::Place::Top, |ui| {
            dialog::heading(ui, tr("Rotate"));
            // (Its label at the dialog's left edge, over the checkboxes,
            // as VectorCraft's field grid has it.)
            ui.horizontal(|ui| {
                let secondary = crate::theme::pal_ui(ui).secondary;
                let l = ui.label(egui::RichText::new(tr("Angle")).color(secondary));
                let r = ui
                    .add_sized(
                        [FIELD_W, 22.0],
                        egui::DragValue::new(&mut d.angle)
                            .speed(1.0)
                            .range(-360.0..=360.0)
                            .max_decimals(3)
                            .suffix("°"),
                    )
                    .labelled_by(l.id)
                    .on_hover_text(tr("A positive angle turns clockwise, as in the Transform panel"));
                // Its first field has the keyboard as it opens, as
                // VectorCraft's does: type the angle, Return.
                if d.fresh {
                    r.request_focus();
                    // (All of it selected, so that what's typed takes its
                    // place: egui does that only for a click on the field.)
                    use egui::text::{CCursor, CCursorRange};
                    let mut state = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
                    let end = d.angle.to_string().chars().count();
                    state
                        .cursor
                        .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                    state.store(ui.ctx(), r.id);
                    d.fresh = false;
                }
                // A quarter turn more, either way: twice is half a turn.
                // The field has the keyboard again after, so Return is OK.
                use crate::icons::Icon;
                for (icon, name, by) in [
                    (Icon::RotateLeft, tr("Rotate Left 90°"), -90.0),
                    (Icon::RotateRight, tr("Rotate Right 90°"), 90.0),
                ] {
                    if crate::theme::icon_button(ui, icon, name, false, crate::theme::PANEL_ICON).clicked() {
                        d.angle = (d.angle + by) % 360.0;
                        d.fresh = true;
                    }
                }
            });
            ui.add_space(6.0);
            ui.checkbox(&mut d.copy, tr("Copy (make a transformed copy)"));
            ui.add_space(8.0 - ui.spacing().item_spacing.y);
            ui.checkbox(&mut d.preview, tr("Preview"));
            dialog::buttons(ui, |ui| {
                ok = dialog::primary(ui, tr("OK"), true).clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter));
                cancel = dialog::secondary(ui, tr("Cancel")).clicked()
                    || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        if ok || cancel {
            // The document as it was; OK then makes the turn, one undo step.
            if let Some(base) = d.base.take() {
                self.ed.doc = base;
                self.ed.dirty = true;
            }
            if ok {
                self.rotate_selected_about(d.origin, d.angle, d.copy);
            }
            return;
        }
        // Preview: the turn made on the document as it was.
        let want = (d.preview && !no_turn(d.angle)).then_some((d.angle, d.copy));
        if want != d.shown {
            if let Some(base) = &d.base {
                self.ed.doc = base.clone();
            }
            match want {
                Some((angle, copy)) => {
                    let base = d.base.get_or_insert_with(|| self.ed.doc.clone());
                    let idx = self.sel_indices();
                    let m = rotate_about(d.origin, angle);
                    let mut doc = base.clone();
                    let turned = if copy {
                        doc.duplicate(&idx, P::default())
                            .and_then(|made| doc.transform(&made, m))
                    } else {
                        doc.transform(&idx, m)
                    };
                    // (One that can't be made isn't shown; OK says why.)
                    if turned.is_ok() {
                        self.ed.doc = doc;
                    }
                }
                None => d.base = None,
            }
            self.ed.dirty = true;
            d.shown = want;
        }
        self.ws.view_tools.rotate.dialog = Some(d);
    }

    /// `Workspace::rotate_subject` (in `zigzag::editor::tools::rotate`), with the window told and answered.
    fn rotate_subject(&self) -> Vec<usize> {
        self.tell_ws();
        self.ws.rotate_subject(&self.ed)
    }

    /// `Workspace::rotate_reference` (in `zigzag::editor::tools::rotate`), with the window told and answered.
    pub fn rotate_reference(&self) -> Option<P> {
        self.tell_ws();
        self.ws.rotate_reference(&self.ed)
    }

    /// `Workspace::rotate_selected_about` (in `zigzag::editor::tools::rotate`), with the window told and answered.
    pub fn rotate_selected_about(&mut self, c: P, deg: f64, copy: bool) -> bool {
        self.tell_ws();
        let r = self.ws.rotate_selected_about(&mut self.ed, c, deg, copy);
        self.after_ws();
        r
    }

    /// `Workspace::open_rotate_dialog` (in `zigzag::editor::tools::rotate`), with the window told and answered.
    pub fn open_rotate_dialog(&mut self, origin: Option<P>) {
        self.tell_ws();
        self.ws.open_rotate_dialog(&mut self.ed, origin);
        self.after_ws();
    }

    /// `Workspace::close_rotate_dialog` (in `zigzag::editor::tools::rotate`), with the window told and answered.
    pub fn close_rotate_dialog(&mut self) {
        self.tell_ws();
        self.ws.close_rotate_dialog(&mut self.ed);
        self.after_ws();
    }

}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::app::Studio;
    #[allow(unused_imports)]
    use crate::cursors::Glyph;
    #[allow(unused_imports)]
    use crate::layout::{DragMode, DragMods};
    #[allow(unused_imports)]
    use eframe::egui::{self, Color32, Key, Pos2, Rect, Shape, Stroke, Vec2};
    #[allow(unused_imports)]
    use zigzag::geom::{P, rotate_about};
    #[allow(unused_imports)]
    use zigzag::i18n::tr;
    use crate::app::{Tool, shape_bounds};
    use eframe::egui::Modifiers;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use zigzag::document::Document;
    use zigzag::geom::{Bounds, affine_apply};

    /// A 20 × 10 mm block up and left of the hoop's center, and a small
    /// square down and right of it.
    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
      <rect id="a" x="10" y="10" width="20" height="10" fill="#c00"/>
      <rect id="b" x="70" y="70" width="10" height="10" fill="#080"/>
    </svg>"##;

    fn studio() -> Harness<'static, Studio> {
        studio_stepping(0.25)
    }

    /// (A frame every `dt` seconds on egui's clock, which is what it
    /// counts a double-click by.)
    fn studio_stepping(dt: f32) -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(dt)
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h.state_mut()
            .set_document(Document::from_svg(ART, "t", None).unwrap());
        h.run_steps(4);
        h
    }

    /// Where the object called `name` is now. (Not by its element's id,
    /// which is rewritten as it's edited.)
    fn index_of(h: &Harness<'_, Studio>, name: &str) -> usize {
        h.state()
            .ed.names
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("{name} among {:?}", h.state().ed.names))
    }

    fn bounds_of(h: &Harness<'_, Studio>, i: usize) -> Bounds {
        shape_bounds(&h.state().ed.doc.shapes[i])
    }

    /// Select the object with this id and take up the Rotate tool.
    fn rotating(h: &mut Harness<'_, Studio>, id: &str) -> Bounds {
        let i = index_of(h, id);
        h.state_mut().set_selection(&[i]);
        h.state_mut().set_tool(Tool::Rotate);
        h.run_steps(2);
        h.state().selection_bounds()
    }

    fn screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        h.state().ws.view.to_screen(h.state().ws.canvas_rect, p)
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(2);
    }

    fn held(h: &mut Harness<'_, Studio>, m: Modifiers) {
        h.event(egui::Event::ModifiersChanged(m));
    }

    /// Press at `from` and move to `to`, the button still down.
    fn press_and_move(h: &mut Harness<'_, Studio>, from: Pos2, to: Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(from + (to - from) * (k as f32 / 4.0));
            h.run_steps(1);
        }
    }

    fn near(a: P, b: P) -> bool {
        (a - b).len() < 0.5
    }

    fn close(b: &Bounds, min: P, max: P) -> bool {
        near(b.min, min) && near(b.max, max)
    }

    #[test]
    fn a_click_places_the_point_and_a_drag_turns_the_selection_about_it() {
        let mut h = studio();
        let b = rotating(&mut h, "a");
        // Until a click places it, the point is the selection's center.
        assert_eq!(h.state().rotate_reference(), Some(b.center()));
        // A click a few points off the block's bottom-right corner lands
        // on the corner.
        let c = b.max;
        let at = screen(&h, c) + Vec2::new(3.0, -2.0);
        click(&mut h, at);
        let at = h.state().rotate_reference().unwrap();
        assert!((at - c).len() < 1e-6, "snapped to the corner: {at:?}");
        assert_eq!(h.state().ed.undo.len(), 0, "placing the point is no edit");

        // A drag from beside the corner to above it: a quarter turn
        // clockwise about the corner, shown as it goes.
        let from = screen(&h, c + P::new(-150.0, 0.0));
        let to = screen(&h, c + P::new(0.0, -150.0));
        press_and_move(&mut h, from, to);
        let s = h.state();
        let m = s.ws.drag.as_ref().expect("turning").m;
        assert!(near(affine_apply(m, c), c), "about the corner");
        assert_eq!(s.ws.drag_label().as_deref(), Some("90°"));
        let (on, shown) = s.moving_blocks().unwrap();
        assert_eq!(shown, m, "the stitches are drawn through the turn");
        assert!(on.iter().any(|x| *x));
        assert_eq!(s.ed.undo.len(), 0, "nothing written until it's let go");
        h.drop_at(to);
        h.run_steps(3);

        let a = index_of(&h, "a");
        let turned = bounds_of(&h, a);
        assert!(
            close(&turned, c + P::new(0.0, -200.0), c + P::new(100.0, 0.0)),
            "{turned:?} about {c:?}"
        );
        assert_eq!(h.state().ed.undo.len(), 1, "one undo step");
        assert!(h.state().ws.status.starts_with("Rotated"));
        assert!(h.state().ws.drag.is_none());
        assert!(
            h.state()
                .ed.doc
                .to_svg()
                .unwrap()
                .contains("transform=\"matrix("),
            "written into the SVG"
        );
        // The point stays for the selection it was placed for, and ⌘D
        // turns about it again.
        assert!(near(h.state().rotate_reference().unwrap(), c));
        h.key_press_modifiers(Modifiers::COMMAND, Key::D);
        h.run_steps(3);
        let again = bounds_of(&h, index_of(&h, "a"));
        assert!(
            close(&again, c, c + P::new(200.0, 100.0)),
            "half a turn about the corner: {again:?}"
        );
        assert_eq!(h.state().ed.undo.len(), 2);
        for _ in 0..2 {
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.run_steps(3);
        }
        assert!(close(&bounds_of(&h, index_of(&h, "a")), b.min, b.max));
    }

    #[test]
    fn a_drag_from_the_reference_point_moves_the_point() {
        let mut h = studio();
        let b = rotating(&mut h, "a");
        let c = b.max;
        // From the point (the center) to beside the block's corner: it
        // lands on the corner, and nothing is turned.
        let from = screen(&h, b.center()) + Vec2::new(2.0, 1.0);
        let to = screen(&h, c) + Vec2::new(3.0, -2.0);
        press_and_move(&mut h, from, to);
        let s = h.state();
        assert!(s.ws.drag.is_none(), "nothing is turning");
        assert!(s.ws.view_tools.rotate.held.unwrap().dist(c) < 1e-6);
        assert!(s.ws.has_active_gesture());
        h.drop_at(to);
        h.run_steps(3);
        let at = h.state().rotate_reference().unwrap();
        assert!(at.dist(c) < 1e-6, "placed on the corner: {at:?}");
        assert!(h.state().ws.view_tools.rotate.held.is_none());
        assert_eq!(h.state().ed.undo.len(), 0, "moving the point is no edit");
        assert!(close(&bounds_of(&h, index_of(&h, "a")), b.min, b.max));

        // Escape leaves the point where it was, and so does what's let go
        // of after it.
        let (from, to) = (screen(&h, c), screen(&h, c + P::new(150.0, 150.0)));
        press_and_move(&mut h, from, to);
        h.key_press(Key::Escape);
        h.run_steps(1);
        h.drop_at(to);
        h.run_steps(3);
        assert!(h.state().rotate_reference().unwrap().dist(c) < 1e-6);
        assert_eq!(h.state().ws.tool, Tool::Rotate);

        // A drag from anywhere else turns the block about the moved point.
        let from = screen(&h, c + P::new(-150.0, 0.0));
        let to = screen(&h, c + P::new(0.0, -150.0));
        press_and_move(&mut h, from, to);
        h.drop_at(to);
        h.run_steps(3);
        let turned = bounds_of(&h, index_of(&h, "a"));
        assert!(close(&turned, c + P::new(0.0, -200.0), c + P::new(100.0, 0.0)), "{turned:?} about {c:?}");
        assert_eq!(h.state().ed.undo.len(), 1);
    }

    #[test]
    fn shift_turns_in_45_degree_steps_and_escape_calls_a_turn_off() {
        let mut h = studio();
        let b = rotating(&mut h, "a");
        let c = b.center();
        let from = screen(&h, c + P::new(300.0, 0.0));
        let to = screen(&h, c + P::new(300.0, 240.0)); // about 38.7°
        press_and_move(&mut h, from, to);
        let angle = |h: &Harness<'_, Studio>| {
            let m = h.state().ws.drag.as_ref().unwrap().m;
            m[1].atan2(m[0]).to_degrees()
        };
        assert!(
            (angle(&h) - 39.0).abs() < 1e-6,
            "whole degrees: {}",
            angle(&h)
        );
        held(&mut h, Modifiers::SHIFT);
        h.hover_at(to + Vec2::new(1.0, 0.0));
        h.run_steps(1);
        assert!((angle(&h) - 45.0).abs() < 1e-6, "{}", angle(&h));
        // Escape: back as it was, the tool and the selection kept.
        held(&mut h, Modifiers::NONE);
        h.key_press(Key::Escape);
        h.run_steps(1);
        h.drop_at(to);
        h.run_steps(3);
        assert_eq!(h.state().ed.undo.len(), 0);
        assert_eq!(h.state().ws.tool, Tool::Rotate);
        assert_eq!(h.state().sel_indices(), vec![index_of(&h, "a")]);
        assert!(close(&bounds_of(&h, index_of(&h, "a")), b.min, b.max));
        assert_eq!(h.state().ed.design.per_shape.len(), h.state().ed.doc.shapes.len());
    }

    #[test]
    fn option_at_release_leaves_a_turned_copy_and_transform_again_goes_round() {
        let mut h = studio();
        let n = h.state().ed.doc.shapes.len();
        let b = rotating(&mut h, "a");
        // The point: the hoop's center (a click near it lands on it).
        let o = P::new(0.0, 0.0);
        let at = screen(&h, o) + Vec2::new(3.0, 2.0);
        click(&mut h, at);
        assert!((h.state().rotate_reference().unwrap() - o).len() < 1e-6);
        // A sixth of a turn, Option down as the button comes up.
        let spoke = |deg: f64| {
            let (s, c) = deg.to_radians().sin_cos();
            o + P::new(200.0 * c, 200.0 * s)
        };
        let (from, to) = (screen(&h, spoke(180.0)), screen(&h, spoke(240.0)));
        press_and_move(&mut h, from, to);
        held(&mut h, Modifiers::ALT);
        h.drop_at(to);
        held(&mut h, Modifiers::NONE);
        h.run_steps(3);

        assert_eq!(h.state().ed.doc.shapes.len(), n + 1, "{}", h.state().ws.status);
        assert_eq!(h.state().ed.undo.len(), 1, "one undo step");
        assert!(h.state().ws.status.starts_with("Copied"));
        let orig = index_of(&h, "a");
        assert!(
            close(&bounds_of(&h, orig), b.min, b.max),
            "the original stays where it was"
        );
        let copy = h.state().sel_index().unwrap();
        assert_ne!(copy, orig, "the copy is selected");
        let step = |k: f64| affine_apply(rotate_about(o, 60.0 * k), b.center());
        let at = bounds_of(&h, copy).center();
        assert!(near(at, step(1.0)), "{at:?} vs {:?}", step(1.0));
        assert_eq!(h.state().ed.design.per_shape.len(), n + 1, "and it's sewn");

        // ⌘D: another copy, a sixth of a turn further round the same
        // point, until the ring is full.
        for k in 2..=5 {
            h.key_press_modifiers(Modifiers::COMMAND, Key::D);
            h.run_steps(3);
            assert_eq!(h.state().ed.doc.shapes.len(), n + k, "{}", h.state().ws.status);
            let at = bounds_of(&h, h.state().sel_index().unwrap()).center();
            assert!(near(at, step(k as f64)), "copy {k}: {at:?}");
        }
        assert_eq!(h.state().ed.undo.len(), 5);
        assert!(close(&bounds_of(&h, index_of(&h, "a")), b.min, b.max));
    }

    #[test]
    fn option_click_opens_the_window_for_an_exact_angle() {
        let mut h = studio();
        let n = h.state().ed.doc.shapes.len();
        let b = rotating(&mut h, "a");
        // Option-click by the other square's corner: the point lands on
        // it and the window opens.
        let corner = bounds_of(&h, index_of(&h, "b")).min;
        held(&mut h, Modifiers::ALT);
        let at = screen(&h, corner) + Vec2::new(-2.0, 3.0);
        click(&mut h, at);
        held(&mut h, Modifiers::NONE);
        h.run_steps(2);
        let d = h.state().ws.view_tools.rotate.dialog.clone().expect("open");
        assert!((d.origin - corner).len() < 1e-6, "{:?}", d.origin);
        assert_eq!((d.angle, d.copy, d.preview), (0.0, false, false));
        assert_eq!(h.state().ed.doc.shapes.len(), n, "a click, not a copy");
        // The angle field has the keyboard: type it, Return.
        h.event(egui::Event::Text("90".into()));
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        assert_eq!(h.state().ed.undo.len(), 1, "{}", h.state().ws.status);
        let want = |p: P| affine_apply(rotate_about(corner, 90.0), p);
        let turned = bounds_of(&h, index_of(&h, "a"));
        assert!(
            near(turned.center(), want(b.center())),
            "{turned:?} about {corner:?}"
        );
        assert!((turned.width() - b.height()).abs() < 0.5, "on its side");

        // Return opens it again, about the same point; with Copy ticked
        // OK leaves the block and adds a turned one, and ⌘D carries on
        // round.
        let b = h.state().selection_bounds();
        h.key_press(Key::Enter);
        h.run_steps(3);
        let d = h.state().ws.view_tools.rotate.dialog.clone().expect("open");
        assert!((d.origin - corner).len() < 1e-6);
        h.state_mut()
            .ws.view_tools
            .rotate
            .dialog
            .as_mut()
            .unwrap()
            .angle = 45.0;
        h.run_steps(1);
        h.get_by_label("Copy (make a transformed copy)").click();
        h.run_steps(2);
        assert_eq!(h.state().ed.doc.shapes.len(), n, "not until OK");
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        assert_eq!(h.state().ed.doc.shapes.len(), n + 1, "{}", h.state().ws.status);
        assert_eq!(h.state().ed.undo.len(), 2);
        let step = |k: f64| affine_apply(rotate_about(corner, 45.0 * k), b.center());
        assert!(close(&bounds_of(&h, index_of(&h, "a")), b.min, b.max));
        let at = bounds_of(&h, h.state().sel_index().unwrap()).center();
        assert!(near(at, step(1.0)), "{at:?}");
        h.key_press_modifiers(Modifiers::COMMAND, Key::D);
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), n + 2);
        let at = bounds_of(&h, h.state().sel_index().unwrap()).center();
        assert!(near(at, step(2.0)), "{at:?}");
    }

    #[test]
    fn the_menu_opens_the_window_and_escape_or_no_angle_changes_nothing() {
        let mut h = studio();
        let a = index_of(&h, "a");
        h.state_mut().set_selection(&[a]);
        h.run_steps(1);
        let b = h.state().selection_bounds();
        // Object › Rotate…, with any tool: about the selection's center.
        h.state_mut()
            .run_action(crate::commands::Action::RotateDialog);
        h.run_steps(2);
        let d = h.state().ws.view_tools.rotate.dialog.clone().expect("open");
        assert!(near(d.origin, b.center()));
        // As VectorCraft's: the angle, Copy, Preview, then Cancel and OK.
        for label in ["Copy (make a transformed copy)", "Preview", "Cancel", "OK"] {
            h.get_by_label(label);
        }
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        assert_eq!(h.state().sel_indices(), vec![a], "only the dialog closed");
        // OK with no angle: nothing to undo. Nor a copy on top.
        for copy in [false, true] {
            h.state_mut()
                .run_action(crate::commands::Action::RotateDialog);
            h.run_steps(2);
            if copy {
                h.get_by_label("Copy (make a transformed copy)").click();
                h.run_steps(1);
            }
            h.get_by_label("OK").click();
            h.run_steps(3);
            assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        }
        assert_eq!(h.state().ed.undo.len(), 0);
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
        // A quarter turn in place.
        h.state_mut()
            .run_action(crate::commands::Action::RotateDialog);
        h.run_steps(2);
        h.state_mut()
            .ws.view_tools
            .rotate
            .dialog
            .as_mut()
            .unwrap()
            .angle = -90.0;
        h.get_by_label("OK").click();
        h.run_steps(3);
        let turned = h.state().selection_bounds();
        assert!(near(turned.center(), b.center()));
        assert!((turned.width() - b.height()).abs() < 0.5);
        assert_eq!(h.state().ed.undo.len(), 1);
    }

    #[test]
    fn a_double_click_places_the_point_and_opens_the_window() {
        let mut h = studio_stepping(1.0 / 60.0);
        let b = rotating(&mut h, "a");
        let at = screen(&h, b.min) + Vec2::new(2.0, 2.0);
        h.hover_at(at);
        h.run_steps(30);
        for k in 0..2 {
            assert!(h.state().ws.view_tools.rotate.dialog.is_none(), "click {k}");
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
            h.run_steps(1);
        }
        h.run_steps(2);
        let d = h.state().ws.view_tools.rotate.dialog.clone().expect("open");
        assert!((d.origin - b.min).len() < 1e-6, "{:?}", d.origin);
        assert_eq!(h.state().ed.undo.len(), 0);
    }

    #[test]
    fn preview_shows_the_turn_and_only_ok_keeps_it() {
        let mut h = studio();
        let n = h.state().ed.doc.shapes.len();
        let b = rotating(&mut h, "a");
        let turn = |deg: f64| affine_apply(rotate_about(b.max, deg), b.center());
        let open = |h: &mut Harness<'_, Studio>, angle: f64| {
            h.state_mut().open_rotate_dialog(Some(b.max));
            h.state_mut()
                .ws.view_tools
                .rotate
                .dialog
                .as_mut()
                .unwrap()
                .angle = angle;
            h.run_steps(2);
        };
        let block = |h: &Harness<'_, Studio>| bounds_of(h, index_of(h, "a")).center();

        // Without Preview nothing shows until OK.
        open(&mut h, 90.0);
        assert!(near(block(&h), b.center()));
        // Preview: the turn shows on the canvas, stitches and all, and
        // follows the angle; it's no edit yet.
        h.get_by_label("Preview").click();
        h.run_steps(3);
        assert!(near(block(&h), turn(90.0)), "{:?}", block(&h));
        assert!(!h.state().ed.dirty, "the stitches are planned for it");
        h.state_mut()
            .ws.view_tools
            .rotate
            .dialog
            .as_mut()
            .unwrap()
            .angle = 30.0;
        h.run_steps(3);
        assert!(near(block(&h), turn(30.0)), "{:?}", block(&h));
        // Copy as well: the block back where it was, a turned copy beside.
        h.get_by_label("Copy (make a transformed copy)").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), n + 1);
        assert!(near(block(&h), b.center()));
        assert_eq!(h.state().ed.undo.len(), 0, "a preview is no edit");
        assert!(!h.state().ed.modified);
        // Cancel: as it was.
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        assert_eq!(h.state().ed.doc.shapes.len(), n);
        assert!(near(block(&h), b.center()));
        assert_eq!(h.state().ed.undo.len(), 0);
        assert_eq!(h.state().ed.design.per_shape.len(), n);

        // Escape does the same; unticking Preview takes the turn off show.
        open(&mut h, 90.0);
        h.get_by_label("Preview").click();
        h.run_steps(3);
        assert!(near(block(&h), turn(90.0)));
        h.get_by_label("Preview").click();
        h.run_steps(3);
        assert!(near(block(&h), b.center()), "preview off");
        h.get_by_label("Preview").click();
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        assert!(near(block(&h), b.center()));
        assert_eq!(h.state().ed.undo.len(), 0);

        // OK with the preview showing: the turn, as one undo step back to
        // the document as it was.
        open(&mut h, 90.0);
        h.get_by_label("Preview").click();
        h.run_steps(3);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(near(block(&h), turn(90.0)));
        assert_eq!(h.state().ed.undo.len(), 1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert!(near(block(&h), b.center()));
        assert_eq!(h.state().ed.doc.shapes.len(), n);
    }

    #[test]
    fn the_quarter_turns_add_to_the_angle_and_ok_makes_the_turn() {
        let mut h = studio_stepping(1.0 / 60.0);
        let b = rotating(&mut h, "a");
        h.state_mut().open_rotate_dialog(None);
        h.run_steps(10);
        let angle = |h: &Harness<'_, Studio>| h.state().ws.view_tools.rotate.dialog.as_ref().unwrap().angle;
        // The dialog's, not the Transform panel's (which has the same two):
        // the ones beside its angle field, nearest the window's middle.
        let press = |h: &mut Harness<'_, Studio>, name: &str| {
            let at = h
                .query_all_by_label(name)
                .map(|n| n.rect().center())
                .min_by(|p, q| (p.x - 700.0).abs().total_cmp(&(q.x - 700.0).abs()))
                .unwrap();
            let at = Pos2::new(at.x as f32, at.y as f32);
            h.hover_at(at);
            h.run_steps(1);
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
            h.run_steps(4);
        };
        // On top of what's typed, which isn't written back over it.
        h.event(egui::Event::Text("30".into()));
        h.run_steps(2);
        press(&mut h, "Rotate Right 90°");
        assert_eq!(angle(&h), 120.0);
        press(&mut h, "Rotate Left 90°");
        press(&mut h, "Rotate Left 90°");
        assert_eq!(angle(&h), -60.0);
        // And typing goes on in the field.
        h.event(egui::Event::Text("0".into()));
        h.run_steps(2);
        assert_eq!(angle(&h), 0.0);
        press(&mut h, "Rotate Right 90°");
        assert_eq!(h.state().ed.undo.len(), 0, "nothing turned until OK");
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert!(h.state().ws.view_tools.rotate.dialog.is_none());
        let t = bounds_of(&h, index_of(&h, "a"));
        assert!(near(t.center(), b.center()), "about its center");
        assert!((t.width() - b.height()).abs() < 0.5 && (t.height() - b.width()).abs() < 0.5, "a quarter turn: {t:?}");
        assert_eq!(h.state().ed.undo.len(), 1);
    }

    #[test]
    fn a_double_click_on_the_tool_opens_its_dialog() {
        let mut h = studio_stepping(1.0 / 60.0);
        let a = index_of(&h, "a");
        h.state_mut().set_selection(&[a]);
        h.run_steps(30);
        let b = h.state().selection_bounds();
        let button = h
            .get_by_role_and_label(egui::accesskit::Role::Button, "Rotate")
            .rect()
            .center();
        h.hover_at(button);
        h.run_steps(2);
        for _ in 0..2 {
            h.drag_at(button);
            h.run_steps(1);
            h.drop_at(button);
            h.run_steps(1);
        }
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Rotate);
        let d = h.state().ws.view_tools.rotate.dialog.clone().expect("open");
        assert!(near(d.origin, b.center()), "about the selection's center");
    }

    #[test]
    fn a_placed_point_goes_when_the_selection_changes() {
        let mut h = studio();
        let b = rotating(&mut h, "a");
        let at = screen(&h, b.min) + Vec2::new(2.0, 2.0);
        click(&mut h, at);
        assert!((h.state().rotate_reference().unwrap() - b.min).len() < 1e-6);
        let other = index_of(&h, "b");
        h.state_mut().set_selection(&[other]);
        h.run_steps(1);
        let ob = h.state().selection_bounds();
        assert_eq!(h.state().rotate_reference(), Some(ob.center()));
        // And it doesn't come back with the selection.
        let a = index_of(&h, "a");
        h.state_mut().set_selection(&[a]);
        h.run_steps(1);
        assert_eq!(h.state().rotate_reference(), Some(b.center()));
        assert!(h.state().ws.view_tools.rotate.origin.is_none());
    }

    #[test]
    fn the_tool_strip_and_shift_r_pick_the_tool_and_a_click_selects() {
        let mut h = studio();
        // Shift+R: R alone is still the Run stitch.
        let a = index_of(&h, "a");
        h.state_mut().set_selection(&[a]);
        h.run_steps(1);
        let kind = h.state().ed.doc.shapes[a].params.kind;
        h.key_press_modifiers(Modifiers::SHIFT, Key::R);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Rotate);
        assert_eq!(
            h.state().ed.doc.shapes[a].params.kind,
            kind,
            "not a stitch type"
        );
        assert_eq!(h.state().ed.undo.len(), 0);
        // The tool strip's button.
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[]);
        h.run_steps(1);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Rotate")
            .click();
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Rotate);
        assert_eq!(h.state().rotate_reference(), None, "nothing to turn");
        // With nothing selected, a click selects what's under the pointer
        // (and places no point).
        let at = screen(&h, bounds_of(&h, a).center());
        click(&mut h, at);
        assert_eq!(h.state().sel_indices(), vec![a]);
        assert!(h.state().ws.view_tools.rotate.origin.is_none());
        assert_eq!(h.state().ws.tool, Tool::Rotate);
    }

    #[test]
    fn lettering_and_live_corners_come_through_a_turn_and_a_turned_copy() {
        let mut h = studio();
        // Round the block's corners (live), and add some text.
        let a = index_of(&h, "a");
        h.state_mut()
            .structural(|d| {
                d.round_corners(&[a], 30.0, Default::default(), &[])?;
                Ok(())
            })
            .unwrap();
        let spec = zigzag::document::TextSpec {
            text: "Hi".into(),
            ..Default::default()
        };
        let text = h.state_mut().add_lettering(&spec, (10.0, -20.0)).unwrap();
        h.run_steps(3);
        let a = index_of(&h, "a");
        let radius = h.state().ed.doc.corner_radius(&[a]).expect("live corners");
        let n = h.state().ed.doc.shapes.len();
        let o = P::new(120.0, 80.0);

        // Turned about a point of their own choosing.
        h.state_mut().set_selection(&[a, text]);
        assert!(h.state_mut().rotate_selected_about(o, 30.0, false));
        h.run_steps(3);
        let s = h.state();
        let sel = s.sel_indices();
        assert_eq!(sel.len(), 2);
        assert_eq!(s.ed.doc.shapes.len(), n);
        for &i in &sel {
            match s.ed.doc.lettering(i) {
                Some(t) => assert_eq!(t.text, "Hi", "still text"),
                None => {
                    let r = s.ed.doc.corner_radius(&[i]).expect("corners still live");
                    assert!((r - radius).abs() < 0.5, "{r} vs {radius}");
                }
            }
        }
        assert_eq!(
            sel.iter()
                .filter(|&&i| s.ed.doc.lettering(i).is_some())
                .count(),
            1
        );

        // And a turned copy of the two: text and live corners again.
        assert!(h.state_mut().rotate_selected_about(o, 120.0, true));
        h.run_steps(3);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes.len(), n + 2, "{}", s.ws.status);
        let copies = s.sel_indices();
        assert_eq!(copies.len(), 2);
        assert!(
            copies.iter().all(|i| !sel.contains(i)),
            "the copies are selected"
        );
        let (mut texts, mut rounded) = (0, 0);
        for &i in &copies {
            match s.ed.doc.lettering(i) {
                Some(t) => {
                    assert_eq!(t.text, "Hi");
                    texts += 1;
                }
                None => {
                    let r = s
                        .ed.doc
                        .corner_radius(&[i])
                        .expect("the copy's corners are live");
                    assert!((r - radius).abs() < 0.5, "{r} vs {radius}");
                    rounded += 1;
                }
            }
        }
        assert_eq!((texts, rounded), (1, 1));
        // It all reads back from the file the same.
        let saved = Document::from_svg(&s.ed.doc.to_svg().unwrap(), "t", None).unwrap();
        assert_eq!(saved.shapes.len(), n + 2);
        let lettered = (0..saved.shapes.len())
            .filter(|&i| saved.lettering(i).is_some())
            .count();
        assert_eq!(lettered, 2);
    }
}
