//! The Eyedropper: see `zigzag::editor::tools::eyedropper`. What's here
//! are its tests, through the window.

#[cfg(test)]
mod tests {
    use crate::app::{Studio, Tool, shape_bounds};
    use eframe::egui;
    use egui::{Key, Pos2, Vec2};
    use egui_kittest::Harness;
    use zigzag::params::Kind;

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

    /// A point on screen inside object `i` (the middle of its box, which
    /// for these is inside it).
    fn on(h: &Harness<'_, Studio>, i: usize) -> Pos2 {
        let s = h.state();
        let b = shape_bounds(&s.ed.doc.shapes[i]);
        s.ws.view.to_screen(s.ws.canvas_rect, b.center())
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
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

    #[test]
    fn e_and_a_click_give_the_selection_the_clicked_objects_look() {
        let mut h = studio();
        let (sun, swoosh) = (named(&h, "sun"), named(&h, "swoosh"));
        let (sun_color, swoosh_color) = {
            let d = &h.state().ed.doc;
            (d.shapes[sun].color, d.shapes[swoosh].color)
        };
        assert_ne!(sun_color, swoosh_color);
        // The sun's fill, made its own: an angle and a spacing to carry.
        {
            let s = h.state_mut();
            s.ed.doc.shapes[sun].params.kind = Some(Kind::Fill);
            s.ed.doc.shapes[sun].params.angle = Some(72.0);
            s.ed.doc.shapes[sun].params.spacing = Some(0.6);
            s.set_selection(&[swoosh]);
        }
        h.run_steps(2);
        h.key_press(Key::E);
        h.run_steps(1);
        assert_eq!(h.state().ws.tool, Tool::Eyedropper);
        assert_eq!(h.state().ws.view_tools.sample_slot, Tool::Eyedropper);
        let undo = h.state().ed.undo.len();
        let at = on(&h, sun);
        click(&mut h, at);
        let s = h.state();
        // The swoosh is a line: it takes the thread and the settings, not
        // a stitch type a line can't be sewn as.
        assert_eq!(s.ed.doc.shapes[swoosh].color, sun_color);
        assert_eq!(s.ed.doc.shapes[swoosh].params.angle, Some(72.0));
        assert_eq!(s.ed.doc.shapes[swoosh].params.spacing, Some(0.6));
        let line = matches!(
            s.ed.doc.shapes[swoosh].geometry,
            zigzag::svg::Geometry::Stroke { .. }
        );
        assert_eq!(
            s.ed.doc.shapes[swoosh].params.kind == Some(Kind::Fill),
            !line,
            "a line isn't made a fill"
        );
        assert_eq!(s.ed.undo.len(), undo + 1, "one undo step");
        // The sun itself is as it was, and still not selected.
        assert_eq!(s.ed.doc.shapes[sun].color, sun_color);
        assert_eq!(s.sel_indices(), vec![swoosh]);
        // Again changes nothing, and adds no step.
        click(&mut h, at);
        assert_eq!(h.state().ed.undo.len(), undo + 1);
        // Empty canvas: nothing.
        let corner = h.state().ws.canvas_rect.left_top() + Vec2::new(6.0, 60.0);
        click(&mut h, corner);
        assert_eq!(h.state().ed.undo.len(), undo + 1);
        assert_eq!(h.state().sel_indices(), vec![swoosh]);
    }

    #[test]
    fn shift_reads_the_thread_alone_and_alt_gives_the_other_way() {
        let mut h = studio();
        let (sun, disc) = (named(&h, "sun"), named(&h, "disc"));
        let (sun_color, disc_color) = {
            let d = &h.state().ed.doc;
            (d.shapes[sun].color, d.shapes[disc].color)
        };
        {
            let s = h.state_mut();
            s.ed.doc.shapes[sun].params.angle = Some(72.0);
            s.ed.doc.shapes[disc].params.angle = Some(10.0);
            s.set_selection(&[disc]);
            s.set_tool(Tool::Eyedropper);
        }
        h.run_steps(2);
        // Shift: the sun's thread onto the disc, whose angle stays.
        let at = on(&h, sun);
        with_mods(&mut h, egui::Modifiers::SHIFT, |h| click(h, at));
        assert_eq!(h.state().ed.doc.shapes[disc].color, sun_color);
        assert_eq!(h.state().ed.doc.shapes[disc].params.angle, Some(10.0));
        h.state_mut().ed.doc.shapes[disc].color = disc_color;
        // Nothing selected: a click only reads; Alt-click then gives what
        // was read to the object clicked. (The disc, clear of the sun: its
        // left edge's middle.)
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        let undo = h.state().ed.undo.len();
        click(&mut h, at);
        assert_eq!(h.state().ed.undo.len(), undo, "reading is no edit");
        assert!(h.state().sel_indices().is_empty());
        let left = {
            let s = h.state();
            let b = shape_bounds(&s.ed.doc.shapes[disc]);
            let p = zigzag::geom::P::new(b.min.x + b.width() * 0.06, b.center().y);
            s.ws.view.to_screen(s.ws.canvas_rect, p)
        };
        with_mods(&mut h, egui::Modifiers::ALT, |h| click(h, left));
        let s = h.state();
        assert_eq!(s.ed.doc.shapes[disc].color, sun_color);
        assert_eq!(s.ed.doc.shapes[disc].params.angle, Some(72.0));
        assert_eq!(s.ed.undo.len(), undo + 1);
        // With a selection, Alt gives the selection's look to what's
        // clicked: the disc's (the sun's, by now) back onto the sun is no
        // change; a new angle on the disc goes to the sun.
        h.state_mut().ed.doc.shapes[disc].params.angle = Some(33.0);
        h.state_mut().set_selection(&[disc]);
        h.run_steps(2);
        with_mods(&mut h, egui::Modifiers::ALT, |h| click(h, at));
        assert_eq!(h.state().ed.doc.shapes[sun].params.angle, Some(33.0));
        assert_eq!(h.state().sel_indices(), vec![disc], "the selection stays");
    }

    #[test]
    fn a_locked_objects_look_is_read_without_its_lock() {
        let mut h = studio();
        let (sun, swoosh) = (named(&h, "sun"), named(&h, "swoosh"));
        {
            let s = h.state_mut();
            s.ed.doc.shapes[sun].params.lock = Some(true);
            s.ed.doc.shapes[sun].params.angle = Some(72.0);
            s.set_selection(&[swoosh]);
            s.set_tool(Tool::Eyedropper);
        }
        h.run_steps(2);
        let at = on(&h, sun);
        click(&mut h, at);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes[swoosh].params.angle, Some(72.0));
        assert!(
            !s.ed.doc.shapes[swoosh].params.locked(),
            "its look, not its lock"
        );
        assert!(s.ed.doc.shapes[sun].params.locked());
        // Nor is a hidden object shown by being given a look.
        let mut h = studio();
        let (sun, disc) = (named(&h, "sun"), named(&h, "disc"));
        {
            let s = h.state_mut();
            s.ed.doc.shapes[disc].params.hide = Some(true);
            s.set_selection(&[disc]);
            s.set_tool(Tool::Eyedropper);
        }
        h.run_steps(2);
        let at = on(&h, sun);
        click(&mut h, at);
        assert!(h.state().ed.doc.shapes[disc].params.hidden());
    }
}
