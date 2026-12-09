//! The tool's code is the editor's (`zigzag::editor::tools::path_text`);
//! what's here is the studio's calls into it, and its tests through the window.
//!
//! Text on a path: the Type on a Path tool, and the brackets that set
//! where along its path the text has its room. Selected, with the
//! Selection or Direct Selection tool, it shows a start, a center and an
//! end bracket. Dragging the start or the end one moves that end; dragging
//! the center one slides the text along the path and, across the path,
//! flips it to the other side (with Cmd or Ctrl held it only slides). Each
//! drag is one undo step. After VectorCraft's `crates/tools/src/pathtype.rs`
//! (MIT OR Apache-2.0).

use crate::app::Studio;
use eframe::egui::{self, Rect};
use zigzag::document::TextSpec;
use zigzag::geom::P;
#[allow(unused_imports)]
pub use zigzag::editor::tools::path_text::*;

impl Studio {
    /// `Workspace::path_brackets` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    #[cfg_attr(not(test), allow(dead_code))]
    fn path_brackets(&self) -> Option<Brackets> {
        self.tell_ws();
        self.ws.path_brackets(&self.ed)
    }

    /// `Workspace::call_off_bracket` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    pub(crate) fn call_off_bracket(&mut self) {
        self.tell_ws();
        self.ws.call_off_bracket(&mut self.ed);
        self.after_ws();
    }

    /// `Workspace::draw_path_brackets` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    pub fn draw_path_brackets(&self, painter: &egui::Painter, rect: Rect) {
        self.tell_ws();
        let mut overlay = zigzag::editor::overlay::Overlay::default();
        let r = self.ws.draw_path_brackets(&self.ed, &mut overlay, rect);
        crate::canvas::paint_overlay(painter, overlay);
        r
    }

    /// `Workspace::path_to_type_on` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    pub(crate) fn path_to_type_on(&self, p: P, tol: f64, plain: bool) -> Option<usize> {
        self.tell_ws();
        self.ws.path_to_type_on(&self.ed, p, tol, plain)
    }

    /// `Workspace::start_on_path` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    pub(crate) fn start_on_path(&self, spec: &mut TextSpec, i: usize, p: P) -> Option<P> {
        self.tell_ws();
        self.ws.start_on_path(&self.ed, spec, i, p)
    }

    /// `Workspace::no_path_there` (in `zigzag::editor::tools::path_text`), with the window told and answered.
    pub(crate) fn no_path_there(&mut self) {
        self.tell_ws();
        self.ws.no_path_there();
        self.after_ws();
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::app::{Studio, Tool};
    #[allow(unused_imports)]
    use eframe::egui::{self, Pos2, Rect, Stroke, Vec2};
    #[allow(unused_imports)]
    use zigzag::bezier::Measured;
    #[allow(unused_imports)]
    use zigzag::document::TextSpec;
    #[allow(unused_imports)]
    use zigzag::geom::{Affine, P, affine_apply, affine_inv};
    #[allow(unused_imports)]
    use zigzag::i18n::tr;
    use super::*;
    use eframe::egui::Modifiers;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use zigzag::document::{Align, Document};

    fn studio(svg: &str) -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().set_document(Document::from_svg(svg, "t", None).unwrap());
        h.run_steps(4);
        h
    }

    fn screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        h.state().ws.view.to_screen(h.state().ws.canvas_rect, p)
    }

    fn click(h: &mut Harness<'_, Studio>, at: Pos2) {
        drag(h, at, at);
    }

    fn drag(h: &mut Harness<'_, Studio>, from: Pos2, to: Pos2) {
        h.hover_at(from);
        h.run_steps(2);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=4 {
            if from != to {
                h.hover_at(from + (to - from) * (k as f32 / 4.0));
                h.run_steps(1);
            }
        }
        h.drop_at(to);
        h.run_steps(4);
    }

    /// A line of text on a path 100 mm long, between two ends, selected.
    fn on_a_line() -> (Harness<'static, Studio>, usize) {
        let mut h = studio(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60"></svg>"#);
        let spec = TextSpec {
            text: "HHH".into(),
            size_mm: 5.0,
            align: Align::Left,
            path: Some(zigzag::bezier::line(P::new(-450.0, 0.0), P::new(450.0, 0.0))),
            path_offset: 0.2,
            path_end: Some(0.7),
            ..TextSpec::default()
        };
        let i = h.state_mut().add_lettering(&spec, (0.0, 0.0)).unwrap();
        h.state_mut().set_tool(Tool::Select);
        h.state_mut().set_selection(&[i]);
        h.run_steps(4);
        (h, i)
    }

    /// Where bracket `b` is taken by its stem, and the way along the path.
    fn grip(h: &Harness<'_, Studio>, b: Bracket) -> (Pos2, Vec2, Vec2) {
        let s = h.state();
        let all = s.path_brackets().expect("brackets");
        let (at, dir, up) = all.stand(&s.ws, s.ws.canvas_rect, all.at(b));
        (at + up * UP * 0.7, dir, up)
    }

    fn spec(h: &Harness<'_, Studio>, i: usize) -> TextSpec {
        h.state().ed.doc.lettering(i).unwrap()
    }

    #[test]
    fn the_brackets_set_where_text_is_on_its_path() {
        let (mut h, i) = on_a_line();
        let span = |h: &Harness<'_, Studio>| {
            let t = spec(h, i);
            (t.path_offset, t.path_end.unwrap())
        };
        let len = {
            let s = h.state();
            let b = s.path_brackets().unwrap();
            let at = |f| b.stand(&s.ws, s.ws.canvas_rect, f).0;
            at(1.0).distance(at(0.0))
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.012, "{a}, not {b}");
        let undo = h.state().ed.undo.len();
        // The end, the start, then both with the center one: each one step.
        let (at, dir, _) = grip(&h, Bracket::End);
        drag(&mut h, at, at + dir * len * 0.1);
        near(span(&h).0, 0.2);
        near(span(&h).1, 0.8);
        assert_eq!(h.state().ed.undo.len(), undo + 1);
        let (at, dir, _) = grip(&h, Bracket::Start);
        drag(&mut h, at, at + dir * len * 0.2);
        near(span(&h).0, 0.4);
        near(span(&h).1, 0.8);
        assert_eq!(h.state().ed.undo.len(), undo + 2);
        let (at, dir, _) = grip(&h, Bracket::Center);
        drag(&mut h, at, at - dir * len * 0.15);
        near(span(&h).0, 0.25);
        near(span(&h).1, 0.65);
        assert_eq!(h.state().ed.undo.len(), undo + 3);
        // Not past the path's end, and as long as it was.
        let (at, dir, _) = grip(&h, Bracket::Center);
        drag(&mut h, at, at + dir * len * 0.45);
        near(span(&h).0, 0.6);
        near(span(&h).1, 1.0);
        // The text itself wasn't moved.
        assert_eq!(h.state().sel_indices(), [i]);
        for _ in 0..4 {
            h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
            h.run_steps(3);
        }
        near(span(&h).0, 0.2);
        near(span(&h).1, 0.7);
        // A press that goes nowhere changes nothing.
        let undo = h.state().ed.undo.len();
        let (at, _, _) = grip(&h, Bracket::End);
        click(&mut h, at);
        assert_eq!(h.state().ed.undo.len(), undo);
    }

    /// Called off partway (a second finger comes down, say), it's as it
    /// was, with no undo step.
    #[test]
    fn a_bracket_called_off_puts_the_text_back() {
        let (mut h, i) = on_a_line();
        let (was, undo) = (spec(&h, i), h.state().ed.undo.len());
        let (at, dir, _) = grip(&h, Bracket::Start);
        h.hover_at(at);
        h.run_steps(2);
        h.drag_at(at);
        h.run_steps(1);
        h.hover_at(at + dir * 60.0);
        h.run_steps(2);
        assert_ne!(spec(&h, i), was);
        h.state_mut().call_off_gesture();
        assert_eq!((spec(&h, i), h.state().ed.undo.len()), (was, undo));
    }

    #[test]
    fn the_center_bracket_flips_text_across_its_path() {
        let (mut h, i) = on_a_line();
        let (at, _, up) = grip(&h, Bracket::Center);
        drag(&mut h, at, at - up * 30.0);
        let t = spec(&h, i);
        assert!(t.path_flip);
        // (In the same place, from the path's other end.)
        assert!((t.path_offset - 0.3).abs() < 0.012, "{}", t.path_offset);
        assert!((t.path_end.unwrap() - 0.8).abs() < 0.012);
        let (at, _, up) = grip(&h, Bracket::Center);
        drag(&mut h, at, at - up * 30.0);
        assert!(!spec(&h, i).path_flip, "and back");
    }

    /// Moved, turned and sized, text still has its brackets at its letters.
    #[test]
    fn the_brackets_go_where_the_text_is_put() {
        let (mut h, i) = on_a_line();
        let check = |h: &Harness<'_, Studio>| {
            let s = h.state();
            let b = s.path_brackets().unwrap();
            let (at, _, up) = b.stand(&s.ws, s.ws.canvas_rect, b.span.0);
            let boxes = s.ed.doc.glyph_boxes(i);
            let to = |p| s.ws.view.to_screen(s.ws.canvas_rect, p);
            let (top, bottom) = boxes[0].left;
            let along = to(top) - to(bottom);
            assert!(up.dot(along.normalized()) > 0.99, "{up:?} {along:?}");
            // (The path's between the top and the bottom of its first letter.)
            let t = (at - to(bottom)).dot(along) / along.length_sq();
            let off = (at - (to(bottom) + along * t)).length();
            assert!(off < 3.0 && (0.0..1.0).contains(&t), "{off} {t}");
        };
        check(&h);
        let turn = zigzag::geom::affine_mul(
            zigzag::geom::translation(P::new(80.0, -60.0)),
            [0.6, 0.8, -0.8, 0.6, 0.0, 0.0],
        );
        h.state_mut().structural(|d| d.transform(&[i], turn)).unwrap();
        h.state_mut().set_selection(&[i]);
        h.run_steps(4);
        check(&h);
        let (at, dir, _) = grip(&h, Bracket::Start);
        drag(&mut h, at, at + dir * 40.0);
        assert!(spec(&h, i).path_offset > 0.22, "{}", spec(&h, i).path_offset);
        check(&h);
        // Only with the tools that select, and for one object.
        h.state_mut().set_tool(Tool::Hand);
        assert!(h.state().path_brackets().is_none());
    }

    const SHAPES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
        <rect id="back" x="0" y="0" width="100" height="60" fill="#203040"/>
        <circle id="ring" cx="50" cy="30" r="20" fill="none" stroke="#c00000" stroke-width="1"/>
    </svg>"##;

    #[test]
    fn the_type_on_a_path_tool_types_on_the_path_clicked() {
        let mut h = studio(SHAPES);
        let at = |h: &Harness<'_, Studio>, name: &str| {
            h.state().ed.names.iter().position(|n| n == name).unwrap()
        };
        let ring = crate::app::shape_bounds(&h.state().ed.doc.shapes[at(&h, "ring")]);
        let count = h.state().ed.doc.shapes.len();
        let steps = h.state().ed.undo.len();
        h.state_mut().set_tool(Tool::TypeOnPath);
        // Inside the ring, and the background: not on any path.
        let at_screen = screen(&h, ring.center());
        click(&mut h, at_screen);
        assert!(h.state().lettering.typing.is_none());
        assert_eq!(h.state().ed.doc.shapes.len(), count, "nothing's made");
        assert!(h.state().ws.status.starts_with("Click a path"), "{}", h.state().ws.status);
        // On the ring's top, not selected: all the way round from there.
        let top = P::new(ring.center().x, ring.min.y + 5.0);
        let at_screen = screen(&h, top);
        click(&mut h, at_screen);
        assert!(h.state().lettering.typing.is_some(), "{}", h.state().ws.status);
        for c in ["H", "I"] {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
        }
        assert_eq!(h.state().ws.tool, Tool::TypeOnPath);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        let i = h.state().sel_index().unwrap();
        let t = spec(&h, i);
        assert_eq!((t.text.as_str(), t.align), ("HI", Align::Left));
        assert_eq!(t.path_end, Some(t.path_offset));
        let ring = at(&h, "ring");
        assert_eq!(h.state().ed.doc.shapes[ring].params.kind, Some(zigzag::params::Kind::Skip));
        let boxes = h.state().ed.doc.glyph_boxes(i);
        let first = (boxes[0].left.0 + boxes[0].left.1) * 0.5;
        assert!(first.dist(top) < 60.0, "it starts where it was clicked: {first:?} {top:?}");
        assert_eq!(h.state().ed.undo.len(), steps + 1, "one step to undo, the path's change in it");
        assert!(h.state().plan_is_current());
        assert_eq!(h.state().ed.design.per_shape[ring_at(&h)], 0, "the path isn't sewn");
        // A letter clicked is edited, not typed over.
        let count = h.state().ed.doc.shapes.len();
        let Geometry::Fill { rings, .. } = &h.state().ed.doc.shapes[i].geometry else {
            panic!("outlines");
        };
        let edge = rings[0][0];
        let at_screen = screen(&h, edge);
        click(&mut h, at_screen);
        assert!(h.state().lettering.typing.as_ref().is_some_and(|t| t.text == "HI"));
        assert_eq!(h.state().ed.doc.shapes.len(), count);
    }
    /// Text put on a path stays there, with nothing typed, however it's
    /// left but for Escape: the path was picked for it.
    #[test]
    fn text_put_on_a_path_stays_when_its_left_untouched() {
        use zigzag::params::Kind;
        let placed = || {
            let mut h = studio(SHAPES);
            let ring = crate::app::shape_bounds(&h.state().ed.doc.shapes[ring_at(&h)]);
            let steps = h.state().ed.undo.len();
            h.state_mut().set_tool(Tool::TypeOnPath);
            let at = screen(&h, P::new(ring.center().x, ring.min.y + 5.0));
            click(&mut h, at);
            assert!(h.state().lettering.typing.as_ref().is_some_and(|t| t.placeholder));
            (h, steps)
        };
        let texts = |h: &Harness<'_, Studio>| -> Vec<String> {
            (0..h.state().ed.doc.shapes.len())
                .filter_map(|i| h.state().ed.doc.lettering(i))
                .filter(|t| t.path.is_some())
                .map(|t| t.text)
                .collect()
        };
        type Leave = fn(&mut Harness<'static, Studio>);
        let ways: [(&str, Leave); 3] = [
            ("a click elsewhere", |h| {
                let at = h.state().ws.canvas_rect.center();
                click(h, at);
            }),
            ("another tool", |h| {
                h.state_mut().set_tool(Tool::Select);
                h.run_steps(4);
            }),
            ("another tab", |h| {
                h.state_mut().run_action(crate::commands::Action::New);
                h.run_steps(3);
                h.state_mut().run_action(crate::commands::Action::PreviousTab);
                h.run_steps(4);
            }),
        ];
        for (what, leave) in ways {
            let (mut h, steps) = placed();
            leave(&mut h);
            assert!(h.state().lettering.typing.is_none(), "{what}");
            assert_eq!(texts(&h), ["Text"], "{what}");
            let ring = ring_at(&h);
            assert_eq!(h.state().ed.doc.shapes[ring].params.kind, Some(Kind::Skip), "{what}");
            assert!(h.state().plan_is_current());
            assert_eq!(h.state().ed.design.per_shape[ring], 0, "{what}: the path isn't sewn");
            // One step to undo: no text, and the path as it was. And back.
            assert_eq!(h.state().ed.undo.len(), steps + 1, "{what}");
            h.state_mut().apply_history(crate::app::History::Undo);
            h.run_steps(4);
            assert!(texts(&h).is_empty(), "{what}");
            assert_ne!(h.state().ed.doc.shapes[ring_at(&h)].params.kind, Some(Kind::Skip), "{what}");
            h.state_mut().apply_history(crate::app::History::Redo);
            h.run_steps(4);
            assert_eq!(texts(&h), ["Text"], "{what}");
            assert_eq!(h.state().ed.doc.shapes[ring_at(&h)].params.kind, Some(Kind::Skip));
        }
        // Escape calls it off, and so does leaving it with no letters: the
        // path's as it was, with nothing to undo.
        for empty in [false, true] {
            let (mut h, steps) = placed();
            if empty {
                h.key_press(egui::Key::Backspace);
                h.run_steps(3);
                let at = h.state().ws.canvas_rect.center();
                click(&mut h, at);
            } else {
                h.key_press(egui::Key::Escape);
                h.run_steps(4);
            }
            assert!(h.state().lettering.typing.is_none());
            assert!(texts(&h).is_empty(), "empty {empty}");
            assert_ne!(h.state().ed.doc.shapes[ring_at(&h)].params.kind, Some(Kind::Skip));
            assert_eq!(h.state().ed.undo.len(), steps, "empty {empty}");
        }
        // Typed in, then left by a click: as typed.
        let (mut h, steps) = placed();
        h.event(egui::Event::Text("HI".into()));
        h.run_steps(3);
        let at = h.state().ws.canvas_rect.center();
        click(&mut h, at);
        assert_eq!((texts(&h), h.state().ed.undo.len()), (vec!["HI".to_string()], steps + 1));
    }

    /// A design for the Type tool to be clicked in, 100 by 60 mm.
    fn to_type_in(objects: &str) -> Harness<'static, Studio> {
        let mut h = studio(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
            <rect id="frame_off" x="0" y="0" width="100" height="60" fill="none" stroke="#888888" stroke-width="0.1"/>
            {objects}</svg>"##
        ));
        h.state_mut().set_tool(Tool::Text);
        h.run_steps(2);
        h
    }

    /// Click at (`x`, `y`) mm of that: the text it starts, if it does, and
    /// whether that's along a path. (What's lit up first is what it takes.)
    fn type_at(h: &mut Harness<'static, Studio>, x: f64, y: f64, alt: bool) -> Option<bool> {
        let frame = h.state().ed.names.iter().position(|n| n.starts_with("frame")).unwrap();
        let corner = crate::app::shape_bounds(&h.state().ed.doc.shapes[frame]).min;
        let p = corner + P::new(x * 10.0, y * 10.0);
        let count = h.state().ed.doc.shapes.len();
        let lit = h.state().path_to_type_on(p, h.state().snap_tol(), alt);
        let selected = h.state().has_selection();
        let held = if alt { Modifiers::ALT } else { Modifiers::NONE };
        h.event(egui::Event::ModifiersChanged(held));
        let at = screen(h, p);
        click(h, at);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(1);
        if h.state().ed.doc.shapes.len() == count {
            assert!(lit.is_none(), "nothing's lit up that isn't taken");
            return None;
        }
        let t = h.state().lettering.typing.as_ref().expect("typing");
        let i = h.state().ed.doc.shapes.iter().position(|s| s.uid == t.uid).unwrap();
        let along = spec(h, i).path.is_some();
        if !selected {
            assert_eq!(lit.is_some(), along, "what's lit up is what's taken");
        }
        Some(along)
    }

    fn is_off(h: &Harness<'_, Studio>, name: &str) -> bool {
        let i = h.state().ed.names.iter().position(|n| n == name).unwrap();
        h.state().ed.doc.shapes[i].params.kind == Some(zigzag::params::Kind::Skip)
    }

    #[test]
    fn the_type_tool_types_along_an_open_line() {
        const LINE: &str = r##"<path id="line" d="M10 30 H90" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        let mut h = to_type_in(LINE);
        let steps = h.state().ed.undo.len();
        assert_eq!(type_at(&mut h, 30.0, 30.0, false), Some(true));
        assert!(h.state().ws.status.contains("no longer sewn"), "{}", h.state().ws.status);
        assert!(is_off(&h, "line"));
        assert_eq!(h.state().ws.tool, Tool::Text);
        h.event(egui::Event::Text("HI".into()));
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        let i = h.state().sel_index().unwrap();
        let t = spec(&h, i);
        assert_eq!((t.text.as_str(), t.path_end), ("HI", None));
        assert!((t.path_offset - 0.25).abs() < 0.02, "from the click: {}", t.path_offset);
        assert_eq!(h.state().ed.undo.len(), steps + 1);
        h.state_mut().apply_history(crate::app::History::Undo);
        h.run_steps(4);
        assert!(!is_off(&h, "line"));
        h.state_mut().apply_history(crate::app::History::Redo);
        h.run_steps(4);
        assert!(is_off(&h, "line"));
        let i = (0..h.state().ed.doc.shapes.len())
            .find(|&i| h.state().ed.doc.lettering(i).is_some())
            .unwrap();
        // On its text, away from any letter, a click edits that: no more
        // text is put on the path.
        let (count, tol) = (h.state().ed.doc.shapes.len(), h.state().snap_tol());
        let line = h.state().ed.names.iter().position(|n| n == "line").unwrap();
        let ends = crate::app::shape_bounds(&h.state().ed.doc.shapes[line]);
        let between = (0..=800)
            .map(|k| ends.min.lerp(ends.max, f64::from(k) / 800.0))
            .find(|&p| h.state().text_at(p, tol) == Some(i) && h.state().pick(p, tol) != Some(i))
            .expect("on the line, by its letters");
        assert_eq!(h.state().path_to_type_on(between, tol, false), None);
        let at = screen(&h, between);
        click(&mut h, at);
        assert!(h.state().lettering.typing.as_ref().is_some_and(|t| t.text == "HI"));
        assert_eq!(h.state().ed.doc.shapes.len(), count);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);

        // Escape, with nothing typed, puts the line back.
        let mut h = to_type_in(LINE);
        assert_eq!(type_at(&mut h, 30.0, 30.0, false), Some(true));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!is_off(&h, "line"));
        assert_eq!(h.state().ed.undo.len(), steps);

        // Away from it, or with Option held, ordinary text: even if it's
        // selected.
        for (y, alt, select) in [(20.0, false, false), (30.0, true, false), (30.0, true, true)] {
            let mut h = to_type_in(LINE);
            if select {
                let i = h.state().ed.names.iter().position(|n| n == "line").unwrap();
                h.state_mut().set_selection(&[i]);
            }
            assert_eq!(type_at(&mut h, 30.0, y, alt), Some(false), "{y} {alt} {select}");
            assert!(!is_off(&h, "line"));
            assert!(h.state().ws.status.contains("Enter for a new line"));
        }
    }

    #[test]
    fn the_type_tool_leaves_what_isnt_an_open_line_in_view() {
        let line = r##"<path id="line" d="M10 30 H90" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        // A closed shape's edge: ordinary text, unless it's selected.
        const RING: &str = r##"<circle id="ring" cx="50" cy="30" r="20" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        let mut h = to_type_in(RING);
        assert_eq!(type_at(&mut h, 50.0, 10.0, false), Some(false));
        assert!(!is_off(&h, "ring"));
        let mut h = to_type_in(RING);
        let ring = h.state().ed.names.iter().position(|n| n == "ring").unwrap();
        h.state_mut().set_selection(&[ring]);
        assert_eq!(type_at(&mut h, 50.0, 10.0, false), Some(true));
        // A filled shape's outline, though its path's open.
        let filled = r##"<path id="filled" d="M20 45 L50 15 L80 45" fill="#00a000" stroke="#c00000" stroke-width="0.5"/>"##;
        let mut h = to_type_in(filled);
        assert_eq!(type_at(&mut h, 35.0, 30.0, false), Some(false));
        // A wide satin: its middle is the line, not all that's sewn.
        let wide = r##"<path id="wide_satin" d="M10 30 H90" fill="none" stroke="#c00000" stroke-width="7"/>"##;
        let mut h = to_type_in(wide);
        assert_eq!(type_at(&mut h, 30.0, 32.5, false), Some(false));
        assert!(!is_off(&h, "wide"));
        let mut h = to_type_in(wide);
        assert_eq!(type_at(&mut h, 30.0, 30.0, false), Some(true));
        // (Type on a Path takes it from anywhere on it, as before.)
        let mut h = to_type_in(wide);
        h.state_mut().set_tool(Tool::TypeOnPath);
        assert_eq!(type_at(&mut h, 30.0, 32.5, true), Some(true));
        // A satin's two rails.
        let rails = r##"<path id="rails_satin" d="M10 28 H90 M10 33 H90" fill="none" stroke="#c00000" stroke-width="0.2"/>"##;
        let mut h = to_type_in(rails);
        assert!(h.state().ed.doc.shapes.iter().any(crate::canvas::is_two_rails));
        assert_eq!(type_at(&mut h, 30.0, 28.0, false), Some(false));
        assert!(!is_off(&h, "rails"));
        // Of two lines in one object, the one that's clicked is closed.
        let both = r##"<path id="both_run" d="M20 10 H50 V25 H20 Z M60 40 H90" fill="none" stroke="#c00000" stroke-width="0.2"/>"##;
        let mut h = to_type_in(both);
        assert_eq!(type_at(&mut h, 35.0, 10.0, false), Some(false));
        let mut h = to_type_in(both);
        assert_eq!(type_at(&mut h, 75.0, 40.0, false), Some(true));
        // Locked: it can't be changed.
        let mut h = to_type_in(&line.replace("id=\"line\"", "id=\"line_lock=1\""));
        assert_eq!(type_at(&mut h, 30.0, 30.0, false), Some(false));
        // Under a patch, locked or not. Over it, or with the patch hidden
        // or not sewn, it's there to see.
        for (patch, over, along) in [
            ("patch", false, false),
            ("patch_lock=1", false, false),
            ("patch_hide=1", false, true),
            ("patch_off", false, true),
            ("patch", true, true),
        ] {
            let patch = format!(r##"<rect id="{patch}" x="20" y="15" width="40" height="30" fill="#0000a0"/>"##);
            let objects = if over { patch + line } else { line.to_string() + &patch };
            let mut h = to_type_in(&objects);
            assert_eq!(type_at(&mut h, 30.0, 30.0, false), Some(along), "{objects}");
            assert_eq!(is_off(&h, "line"), along);
        }
    }

    fn has(h: &Harness<'_, Studio>, name: &str) -> bool {
        h.state().ed.names.iter().any(|n| n == name)
    }

    fn texts(h: &Harness<'_, Studio>) -> Vec<usize> {
        (0..h.state().ed.doc.shapes.len()).filter(|&i| h.state().ed.doc.is_lettering(i)).collect()
    }

    /// "HI" put on the path at (`x`, `y`) mm of [`to_type_in`]'s design.
    fn put_on(h: &mut Harness<'static, Studio>, x: f64, y: f64) {
        h.state_mut().set_tool(Tool::TypeOnPath);
        h.state_mut().set_selection(&[]);
        h.run_steps(2);
        assert_eq!(type_at(h, x, y, false), Some(true));
        h.event(egui::Event::Text("HI".into()));
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        h.state_mut().set_tool(Tool::Select);
        h.run_steps(2);
    }

    fn delete(h: &mut Harness<'static, Studio>, of: &[usize]) {
        h.state_mut().set_selection(of);
        h.state_mut().run_action(crate::commands::Action::Delete);
        h.run_steps(4);
    }

    #[test]
    fn the_path_goes_with_the_last_text_on_it() {
        use crate::app::History;
        const LINE: &str = r##"<path id="line" d="M10 30 C30 10 60 50 90 30" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        const RING: &str = r##"<circle id="ring" cx="50" cy="30" r="20" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        for (name, svg, x, y) in [("line", LINE, 10.5, 29.5), ("ring", RING, 50.0, 10.0)] {
            let mut h = to_type_in(svg);
            put_on(&mut h, x, y);
            assert!(has(&h, name) && is_off(&h, name));
            let steps = h.state().ed.undo.len();
            let t = texts(&h);
            delete(&mut h, &t);
            assert!(!has(&h, name) && texts(&h).is_empty(), "{name}");
            assert!(h.state().ws.status.contains("with the path"), "{}", h.state().ws.status);
            assert!(h.state().ed.names.iter().any(|n| n.starts_with("frame")), "and nothing else");
            // One step to undo, for them both.
            assert_eq!(h.state().ed.undo.len(), steps + 1);
            h.state_mut().apply_history(History::Undo);
            h.run_steps(4);
            assert!(is_off(&h, name) && texts(&h).len() == 1);

            // Moved, flipped, saved and opened again: still its path.
            let i = texts(&h)[0];
            h.state_mut().set_selection(&[i]);
            assert!(h.state_mut().transform_selected(
                zigzag::geom::translation(P::new(40.0, 70.0)),
                "Moved"
            ));
            let mut flipped = spec(&h, i);
            flipped.flip_path();
            h.state_mut().ed.doc.set_lettering(i, &flipped).unwrap();
            let saved = h.state().ed.doc.to_svg().unwrap();
            let mut h = studio(&saved);
            let t = texts(&h);
            delete(&mut h, &t);
            assert!(!has(&h, name) && texts(&h).is_empty(), "{name}, opened again");
        }

        // Two texts on it: it goes with the last.
        let mut h = to_type_in(RING);
        put_on(&mut h, 50.0, 10.0);
        put_on(&mut h, 50.0, 50.0);
        let t = texts(&h);
        assert_eq!(t.len(), 2);
        delete(&mut h, &t[..1]);
        assert!(has(&h, "ring") && texts(&h).len() == 1);
        assert!(!h.state().ws.status.contains("with the path"));
        let t = texts(&h);
        delete(&mut h, &t);
        assert!(!has(&h, "ring"));
        // And with both at once.
        h.state_mut().apply_history(History::Undo);
        h.state_mut().apply_history(History::Undo);
        h.run_steps(4);
        let t = texts(&h);
        assert_eq!(t.len(), 2);
        delete(&mut h, &t);
        assert!(!has(&h, "ring") && texts(&h).is_empty());

        // Every letter deleted, and left.
        let mut h = to_type_in(LINE);
        put_on(&mut h, 10.5, 29.5);
        let i = texts(&h)[0];
        let at = h.state().ed.doc.glyph_boxes(i)[0].left.0;
        h.state_mut().edit_text_at(i, at);
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        h.run_steps(2);
        h.key_press(egui::Key::Backspace);
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!has(&h, "line") && texts(&h).is_empty());
        h.state_mut().apply_history(History::Undo);
        h.run_steps(4);
        assert!(is_off(&h, "line") && texts(&h).len() == 1);
    }

    #[test]
    fn a_path_thats_more_than_its_texts_stays() {
        use zigzag::params::Kind;
        const RING: &str = r##"<circle id="ring" cx="50" cy="30" r="20" fill="none" stroke="#c00000" stroke-width="0.5"/>"##;
        let placed = |svg: &str| {
            let mut h = to_type_in(svg);
            put_on(&mut h, 50.0, 10.0);
            h
        };
        let at = |h: &Harness<'_, Studio>, name: &str| {
            h.state().ed.names.iter().position(|n| n == name).unwrap()
        };
        let gone = |h: &mut Harness<'static, Studio>| {
            let t = texts(h);
            delete(h, &t);
            assert!(texts(h).is_empty());
            !has(h, "ring")
        };
        // Sewn again, locked or hidden.
        type Change = fn(&mut zigzag::params::Params);
        let changes: [Change; 3] = [
            |p| p.kind = Some(Kind::Run),
            |p| p.lock = Some(true),
            |p| p.hide = Some(true),
        ];
        for (k, change) in changes.into_iter().enumerate() {
            let mut h = placed(RING);
            let ring = at(&h, "ring");
            h.state_mut()
                .structural(|d| {
                    change(&mut d.shapes[ring].params);
                    Ok(())
                })
                .unwrap();
            h.run_steps(4);
            assert!(!gone(&mut h), "{k}");
        }
        // A shape whose outline's still sewn.
        let filled = RING.replace("fill=\"none\"", "fill=\"#00a000\"");
        let mut h = placed(&filled);
        let parts: Vec<Option<Kind>> = h
            .state()
            .ed.doc
            .shapes
            .iter()
            .filter(|s| s.id.starts_with("ring"))
            .map(|s| s.params.kind)
            .collect();
        assert!(parts.len() == 2 && parts.contains(&Some(Kind::Skip)), "{parts:?}");
        assert!(parts.iter().any(|k| *k != Some(Kind::Skip)), "{parts:?}");
        assert!(!gone(&mut h));
        // With that off too, they both go.
        let mut h = placed(&filled);
        h.state_mut()
            .structural(|d| {
                for s in d.shapes.iter_mut().filter(|s| s.id.starts_with("ring")) {
                    s.params.kind = Some(Kind::Skip);
                }
                Ok(())
            })
            .unwrap();
        h.run_steps(4);
        assert!(gone(&mut h));
        assert!(h.state().ed.doc.shapes.iter().all(|s| !s.id.starts_with("ring")));
        // Another just like it, in the same place: it could be either.
        let twin = RING.replace("id=\"ring\"", "id=\"twin_off\"");
        let mut h = placed(&format!("{twin}{RING}"));
        assert!(!gone(&mut h) && has(&h, "twin"));
        // One elsewhere: its own's the one in its place. Once the text's
        // been moved, it could be either, sewn or not.
        for (twin, moved) in [("twin_off", false), ("twin_off", true), ("twin_run", true)] {
            let twin = RING
                .replace("id=\"ring\"", &format!("id=\"{twin}\""))
                .replace("cx=\"50\"", "cx=\"70\"");
            let mut h = placed(&format!("{twin}{RING}"));
            if moved {
                let i = texts(&h)[0];
                h.state_mut().set_selection(&[i]);
                assert!(h.state_mut().transform_selected(
                    zigzag::geom::translation(P::new(0.0, 90.0)),
                    "Moved"
                ));
                h.run_steps(4);
            }
            assert_eq!(gone(&mut h), !moved, "{twin} {moved}");
            assert!(has(&h, "twin"));
        }
        // One that's another size isn't it.
        let mut h = placed(&format!(
            "{}{RING}",
            RING.replace("id=\"ring\"", "id=\"small_off\"").replace("r=\"20\"", "r=\"19\"")
        ));
        assert!(gone(&mut h) && has(&h, "small"));
        // Ordinary text has none, and an agent is told its path stays.
        let mut h = to_type_in(&RING.replace("id=\"ring\"", "id=\"ring_off\""));
        assert_eq!(type_at(&mut h, 50.0, 30.0, false), Some(false));
        h.event(egui::Event::Text("HI".into()));
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(!gone(&mut h));
        let mut h = placed(RING);
        let name = h.state().ed.names[texts(&h)[0]].clone();
        let r = h
            .state_mut()
            .run_tool("delete_object", &serde_json::json!({ "object": name }));
        assert!(!r.is_error);
        assert!(texts(&h).is_empty() && has(&h, "ring"));
    }

    fn ring_at(h: &Harness<'_, Studio>) -> usize {
        h.state().ed.names.iter().position(|n| n == "ring").unwrap()
    }

    /// A bracket in hand, its text changed: undoing, another edit and
    /// another document each call it off first, and nothing's left of it.
    #[test]
    fn a_bracket_in_hand_is_let_go_by_whatever_changes_the_document() {
        type Act = fn(&mut Studio);
        let acts: [(&str, Act); 3] = [
            ("undo", |s| {
                s.apply_history(crate::app::History::Undo);
                s.apply_history(crate::app::History::Redo);
            }),
            ("edit", |s| {
                let _ = s.structural(|d| d.delete(99));
            }),
            ("tab", |s| s.run_action(crate::commands::Action::New)),
        ];
        for (what, act) in acts {
            let (mut h, i) = on_a_line();
            let was = spec(&h, i);
            let s = h.state_mut();
            let b = s.path_brackets().unwrap();
            let now = TextSpec { path_end: Some(0.9), ..was.clone() };
            s.push_undo(s.ed.stable.clone());
            s.ed.doc.set_lettering(i, &now).unwrap();
            s.ws.bracket = Some(BracketDrag {
                brackets: b,
                which: Bracket::End,
                from: Pos2::ZERO,
                grab: 0.0,
                moving: true,
                changed: true,
                last: None,
            });
            assert!(s.mid_gesture(), "an agent's call waits for it");
            act(s);
            assert!(s.ws.bracket.is_none() && !s.mid_gesture(), "{what}");
            if what == "tab" {
                s.switch_tab(0);
            }
            assert_eq!(s.ed.doc.lettering(i).and_then(|t| t.path_end), was.path_end, "{what}");
        }
    }

    use zigzag::svg::Geometry;

    /// What's said of lettering's label, in the panel.
    fn says(h: &Harness<'_, Studio>, what: &str) -> bool {
        let dock = h.state().ws.canvas_rect.max.x;
        h.query_all_by_role(egui::accesskit::Role::Label)
            .filter(|n| n.rect().left() > dock)
            .any(|n| n.accesskit_node().value().as_deref() == Some(what))
    }

    /// Link Letters is set in the Text panel, with the text's other
    /// settings: off, then a jump at 3 mm, then a run, then off again.
    #[test]
    fn link_letters_is_set_in_the_text_panel() {
        use zigzag::params::Link;
        let (mut h, i) = on_a_line();
        h.state_mut().prefs.advanced = true;
        h.state_mut().dock.reveal(crate::dock::PanelId::Lettering);
        h.run_steps(4);
        assert!(says(&h, "Link"));
        assert_eq!(spec(&h, i).link, None);
        // (The row's own: "Run" names a stitch type on screen too.)
        let row = h.get_by_label("Jump").rect().center().y;
        // (The one that's on, clicked again, turns it off.)
        for (name, want) in [("Jump", Some((Link::Jump, 3.0))), ("Run", Some((Link::Run, 3.0))), ("Run", None)] {
            h.query_all_by_label(name)
                .find(|n| (n.rect().center().y - row).abs() < 2.0)
                .unwrap_or_else(|| panic!("no {name} on the Link row"))
                .click();
            h.run_steps(4);
            assert_eq!(spec(&h, i).link, want, "{name}");
        }
    }

    /// Straight text has no baseline, width or stitch type to set. Text on
    /// a path, or on an arc from before, can be set along it or
    /// straightened; stretched, put back.
    #[test]
    fn the_lettering_panel_shows_what_a_text_has() {
        let (mut h, i) = on_a_line();
        h.state_mut().prefs.advanced = true;
        h.state_mut().dock.reveal(crate::dock::PanelId::Lettering);
        h.run_steps(4);
        assert!(says(&h, "Range") && says(&h, "Side") && says(&h, "Baseline"));
        for gone in ["Radius", "Scale", "Case", "Width"] {
            assert!(!says(&h, gone), "{gone}");
        }
        h.get_by_label("Straighten").click();
        h.run_steps(4);
        let t = spec(&h, i);
        assert!(t.path.is_none() && t.path_end.is_none());
        assert!(!says(&h, "Baseline") && !says(&h, "Range"));
        // An arc: still its own, and still set by its radius.
        let arc = TextSpec { arc_mm: -30.0, ..t.clone() };
        h.state_mut().update_lettering(i, &arc).unwrap();
        h.run_steps(4);
        assert!(says(&h, "Radius") && says(&h, "Baseline") && !says(&h, "Range"));
        assert_eq!(spec(&h, i).arc_mm, -30.0);
        h.get_by_label("Straighten").click();
        h.run_steps(4);
        assert_eq!(spec(&h, i).arc_mm, 0.0);
        // Stretched, both ways: back in one go.
        let wide = TextSpec { h_scale: 141.0, v_scale: 120.0, ..spec(&h, i) };
        h.state_mut().update_lettering(i, &wide).unwrap();
        h.run_steps(4);
        assert!(says(&h, "Width"));
        h.get_by_label("Reset").click();
        h.run_steps(4);
        let t = spec(&h, i);
        assert_eq!((t.h_scale, t.v_scale), (100.0, 100.0));
        assert!(!says(&h, "Width"));
    }
}
