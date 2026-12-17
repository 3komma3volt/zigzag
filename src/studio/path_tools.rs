//! The tool's code is the editor's (`zigzag::editor::tools::path_tools`);
//! what's here is the Simplify and Clean Up windows (egui's), the studio's calls into the tools, and their tests through the window.
//!
//! The Brush group's clean-up tools, after VectorCraft's: Smooth (drag along
//! a selected path to take the wobble out of it), Path Eraser (drag across
//! one to cut that part away) and Join (scrub between two open ends to join
//! them). Plus Object › Path › Simplify… and Clean Up….

use crate::app::Studio;
use crate::theme::space;
use eframe::egui::{self, Color32, Key, Vec2};
use zigzag::bezier::{self};
use zigzag::document::{CleanUp, CleanUpReport};
use zigzag::pathtools::{self};
use zigzag::{i18n::tr, tr, trn};
#[allow(unused_imports)]
pub use zigzag::editor::tools::path_tools::*;

impl Studio {
    /// A dialog is previewing into the document: nothing else may edit it.
    pub fn previewing(&self) -> bool {
        self.layout.corner_dialog.is_some()
            || self.layout.simplify_dialog.is_some()
            || self.layout.distort_dialog.is_some()
            || self.layout.design_dialog.is_some()
            || self.ws.view_tools.rotate.dialog.is_some()
    }

    /// Open Object › Path › Simplify… for the selection.
    pub fn open_simplify_dialog(&mut self) {
        let indices = self.sel_indices();
        if indices.is_empty() {
            return;
        }
        let mut b = zigzag::geom::Bounds::empty();
        for &i in &indices {
            if let Ok(p) = self.ed.doc.edit_path(i) {
                let pb = bezier::bounds(&p);
                if !pb.is_empty() {
                    b.add(pb.min);
                    b.add(pb.max);
                }
            }
        }
        let size = if b.is_empty() {
            0.0
        } else {
            b.width().max(b.height()) / pathtools::PT
        };
        let auto_level = pathtools::auto_simplify_level(size);
        let before = points(&self.ed.doc, &indices);
        self.layout.simplify_dialog = Some(SimplifyDialog {
            level: auto_level,
            auto: true,
            auto_level,
            base: self.ed.doc.clone(),
            indices,
            shown: None,
            before,
            after: before,
        });
    }

    /// The Simplify window, previewing on the canvas as the slider moves.
    pub fn simplify_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.layout.simplify_dialog.take() else {
            return;
        };
        let (mut ok, mut cancel) = (false, false);
        use crate::dialog;
        let id = egui::Id::unique("simplify");
        dialog::show(ctx, id, dialog::Place::Top, |ui| {
            dialog::heading(ui, tr("Simplify"));
            ui.horizontal(|ui| {
                let p = crate::theme::pal_ui(ui);
                ui.label(
                    egui::RichText::new(tr("Fewer points"))
                        .size(12.0)
                        .color(p.secondary),
                );
                let r = ui
                    .add(
                        egui::Slider::new(&mut d.level, 0.0..=100.0)
                            .show_value(false)
                            .step_by(1.0),
                    )
                    .on_hover_text(tr("Left for fewer points, right to keep closer to the original"));
                if r.changed() {
                    d.auto = false;
                }
                ui.label(
                    egui::RichText::new(tr("More detail"))
                        .size(12.0)
                        .color(p.secondary),
                );
            });
            if ui
                .checkbox(&mut d.auto, tr("Auto-Simplify"))
                .on_hover_text(tr("The level for the selection's size"))
                .changed()
                && d.auto
            {
                d.level = d.auto_level;
            }
            crate::theme::caption(
                ui,
                &if d.after < d.before {
                    trn!(
                        "{n} point, {after} after simplifying.",
                        "{n} points, {after} after simplifying.",
                        n = d.before,
                        after = d.after
                    )
                } else {
                    trn!(
                        "{n} point: already as simple as this level gets.",
                        "{n} points: already as simple as this level gets.",
                        n = d.before
                    )
                },
            );
            dialog::buttons(ui, |ui| {
                ok = dialog::primary(ui, tr("OK"), true).clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter));
                cancel = dialog::secondary(ui, tr("Cancel")).clicked()
                    || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        if d.shown != Some(d.level) {
            let mut doc = d.base.clone();
            let tol = pathtools::simplify_level_tolerance(d.level) * pathtools::PT;
            let removed = doc.simplify_paths(&d.indices, tol).unwrap_or(0);
            d.after = d.before.saturating_sub(removed);
            self.ed.doc = doc;
            self.ed.dirty = true;
            d.shown = Some(d.level);
        }
        let uids: Vec<usize> = d
            .indices
            .iter()
            .filter_map(|&i| d.base.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        if ok {
            let after = std::mem::replace(&mut self.ed.doc, d.base.clone());
            if d.after < d.before {
                let _ = self.structural(|doc| {
                    *doc = after;
                    Ok(())
                });
                self.ws.status = trn!(
                    "Simplified: {n} point, {before} before.",
                    "Simplified: {n} points, {before} before.",
                    n = d.after,
                    before = d.before
                );
            }
            self.restore_selection(&uids);
            self.ed.dirty = true;
        } else if cancel {
            self.ed.doc = d.base;
            self.restore_selection(&uids);
            self.ed.dirty = true;
        } else {
            self.layout.simplify_dialog = Some(d);
        }
    }

    /// Cancel a previewing dialog (Escape), putting the document back.
    pub fn cancel_previews(&mut self) {
        if let Some(d) = self.layout.corner_dialog.take() {
            self.ed.doc = d.base;
            self.ed.dirty = true;
        }
        if let Some(d) = self.layout.simplify_dialog.take() {
            self.ed.doc = d.base;
            self.ed.dirty = true;
        }
        if let Some(d) = self.layout.design_dialog.take() {
            self.ed.doc = d.base;
            self.ed.dirty = true;
        }
        self.cancel_distort_dialog();
        self.close_rotate_dialog();
    }

    /// Open Object › Path › Clean Up….
    pub fn open_cleanup_dialog(&mut self) {
        self.layout.cleanup_dialog = Some(CleanUpDialog {
            opt: CleanUp::default(),
            found: None,
        });
    }

    /// The Clean Up window: what to take out, with how much of each is there.
    pub fn cleanup_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.layout.cleanup_dialog.take() else {
            return;
        };
        if d.found.is_none_or(|(o, _)| o != d.opt) {
            let mut doc = self.ed.doc.clone();
            let r = doc.clean_up(&d.opt, true).unwrap_or_default();
            d.found = Some((d.opt, r));
        }
        let found = d.found.map(|f| f.1).unwrap_or_default();
        let (mut ok, mut cancel) = (false, false);
        let mut open = true;
        let window = egui::Window::new(tr("Clean Up"))
            .id(egui::Id::unique("clean-up-window"))
            .title_frame(crate::theme::title_frame(ctx))
            .open(&mut open)
            .resizable(false)
            .collapsible(false);
        crate::dialog::opens(window, ctx, egui::Align2::CENTER_TOP, Vec2::new(0.0, 90.0))
            .show(ctx, |ui| {
                let count = |n: usize| {
                    if n == 0 {
                        format!(" ({})", tr("none"))
                    } else {
                        format!(" ({n})")
                    }
                };
                ui.checkbox(
                    &mut d.opt.stray,
                    format!("{}{}", tr("Stray points"), count(found.stray)),
                )
                .on_hover_text(tr("Objects with only one point, or no size at all"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.opt.specks, tr("Objects smaller than"))
                        .on_hover_text(tr("Too small to sew: they stitch as a knot"));
                    let mut mm = d.opt.speck / 10.0;
                    if ui
                        .add_enabled(
                            d.opt.specks,
                            crate::units::drag_mm(&mut mm, 0.1..=10.0, 0.05),
                        )
                        .changed()
                    {
                        d.opt.speck = mm * 10.0;
                    }
                    ui.label(count(found.specks).trim());
                });
                ui.checkbox(
                    &mut d.opt.points,
                    format!("{}{}", tr("Extra points"), count(found.points)),
                )
                .on_hover_text(tr(
                    "Points on top of each other, and points in the middle of straight lines",
                ));
                ui.add_space(space::S);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width().max(240.0), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let accent = crate::theme::pal_ui(ui).accent;
                        ok = ui
                            .add_enabled(
                                found.total() > 0,
                                egui::Button::new(egui::RichText::new(tr("OK")).color(Color32::WHITE))
                                    .fill(accent),
                            )
                            .clicked()
                            || (found.total() > 0 && ui.input(|i| i.key_pressed(Key::Enter)));
                        cancel = ui.button(tr("Cancel")).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape));
                    },
                );
            });
        if ok {
            let opt = d.opt;
            let mut done = CleanUpReport::default();
            match self.structural(|doc| {
                done = doc.clean_up(&opt, false)?;
                Ok(())
            }) {
                Ok(()) => {
                    self.set_selection(&[]);
                    self.ws.status = cleanup_status(&done);
                }
                Err(e) => {
                    self.ws.status = tr!("Couldn't clean up: {error}", error = format!("{e:#}"));
                }
            }
        } else if !(cancel || !open) {
            self.layout.cleanup_dialog = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::app::{Studio, Tool};
    #[allow(unused_imports)]
    use crate::theme::space;
    #[allow(unused_imports)]
    use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke, Vec2};
    #[allow(unused_imports)]
    use zigzag::bezier::{self, BezPath};
    #[allow(unused_imports)]
    use zigzag::document::{CleanUp, CleanUpReport, Document};
    #[allow(unused_imports)]
    use zigzag::geom::P;
    #[allow(unused_imports)]
    use zigzag::pathtools::{self, End};
    #[allow(unused_imports)]
    use zigzag::{i18n::tr, tr, trn};
    use crate::commands::Action;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// A wobbly hand-drawn line, two lines end to end, a box and a speck.
    fn art() -> String {
        let mut d = String::from("M10 50");
        for k in 1..=40 {
            let x = 10.0 + 2.0 * k as f64;
            let y = 50.0 + 0.4 * (x / 6.0).sin() + if k % 2 == 0 { 0.06 } else { -0.06 };
            d.push_str(&format!(" L{x:.3} {y:.3}"));
        }
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
  <path id="wob" d="{d}" stroke="#000" fill="none" stroke-width="0.4"/>
  <path id="a" d="M20 80 L45 80" stroke="#00c" fill="none" stroke-width="0.4"/>
  <path id="b" d="M50 80 L80 80" stroke="#00c" fill="none" stroke-width="0.4"/>
  <rect id="box" x="20" y="15" width="20" height="20" fill="#c00"/>
  <rect id="speck" x="70" y="20" width="0.3" height="0.3" fill="#0a0"/>
</svg>"##
        )
    }

    fn studio() -> Harness<'static, Studio> {
        // (A file of its own per test: they run at once, and a reader of a
        // file another test is rewriting would get half of it.)
        static NTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nth = NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tl-pathtools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("art-{nth}.svg"));
        std::fs::write(&file, art()).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(file), None),
            );
        h.run_steps(4);
        h
    }

    fn find(h: &Harness<'_, Studio>, id: &str) -> Option<usize> {
        let tagged = format!("{id}_");
        h.state()
            .ed.doc
            .shapes
            .iter()
            .position(|s| s.id == id || s.id.starts_with(&tagged))
    }

    fn path(h: &Harness<'_, Studio>, id: &str) -> BezPath {
        h.state().ed.doc.edit_path(find(h, id).unwrap()).unwrap()
    }

    fn screen(h: &Harness<'_, Studio>, p: P) -> Pos2 {
        h.state().ws.view.to_screen(h.state().ws.canvas_rect, p)
    }

    /// Drag through `pts` (screen), a few steps between each.
    fn drag(h: &mut Harness<'_, Studio>, pts: &[Pos2]) {
        h.hover_at(pts[0]);
        h.run_steps(1);
        h.drag_at(pts[0]);
        h.run_steps(1);
        for w in pts.windows(2) {
            for k in 1..=4 {
                h.hover_at(w[0] + (w[1] - w[0]) * (k as f32 / 4.0));
                h.run_steps(1);
            }
        }
        h.drop_at(pts[pts.len() - 1]);
        h.run_steps(3);
    }

    fn count(p: &BezPath) -> usize {
        p.iter().map(|sp| sp.anchors.len()).sum()
    }

    #[test]
    fn the_brush_slot_holds_the_clean_up_tools() {
        let mut h = studio();
        // Hold the Brush down: its group's flyout.
        let brush = h.get_by_label("Brush").rect().center();
        h.hover_at(brush);
        h.run_steps(1);
        h.drag_at(brush);
        h.run_steps(40);
        for name in ["Brush Tool", "Smooth Tool", "Path Eraser Tool", "Join Tool"] {
            h.get_by_label(name);
        }
        let item = h.get_by_label("Path Eraser Tool").rect().center();
        h.hover_at(item);
        h.run_steps(1);
        h.drop_at(item);
        h.run_steps(3);
        assert_eq!(h.state().ws.tool, Tool::PathEraser);
        assert_eq!(h.state().ws.view_tools.brush_slot, Tool::PathEraser);
    }

    #[test]
    fn smoothing_along_a_wobbly_line_takes_points_out() {
        let mut h = studio();
        let before = path(&h, "wob");
        assert_eq!(count(&before), 41);
        h.state_mut().set_tool(Tool::Smooth);
        // Nothing selected: the drag starts on the line and takes it.
        let a = &before[0].anchors;
        let pts: Vec<Pos2> = [2, 12, 22, 32, 40]
            .iter()
            .map(|&k| screen(&h, a[k].p))
            .collect();
        drag(&mut h, &pts);
        let after = path(&h, "wob");
        assert!(count(&after) < 20, "{} points", count(&after));
        assert_eq!(h.state().sel_indices(), vec![find(&h, "wob").unwrap()]);
        // One undo step puts it back.
        h.state_mut().apply_history(crate::app::History::Undo);
        h.run_steps(2);
        assert_eq!(count(&path(&h, "wob")), 41);
    }

    #[test]
    fn the_path_eraser_cuts_a_line_in_two() {
        let mut h = studio();
        let i = find(&h, "a").unwrap();
        h.state_mut().set_selection(&[i]);
        h.state_mut().set_tool(Tool::PathEraser);
        let line = path(&h, "a");
        let mid = (line[0].anchors[0].p + line[0].anchors[1].p) * 0.5;
        let c = screen(&h, mid);
        drag(
            &mut h,
            &[c + Vec2::new(0.0, -30.0), c + Vec2::new(0.0, 30.0)],
        );
        let cut = path(&h, "a");
        assert_eq!(cut.len(), 2, "{cut:?}");
        h.state_mut().run_action(Action::Pathfinder(zigzag::document::Pathfinder::Divide));
        h.run_steps(1);
        let pieces = h.state().sel_indices();
        assert_eq!(pieces.len(), 2, "{}", h.state().ws.status);
        for i in pieces {
            assert_eq!(h.state().ed.doc.edit_path(i).unwrap().len(), 1);
            assert!(h.state().ed.doc.shapes[i].groups.is_empty());
        }
        h.state_mut().apply_history(crate::app::History::Undo);
        h.run_steps(1);
        assert_eq!(path(&h, "a"), cut);
        // Release Compound Path also works, keeping the pieces grouped.
        let i = find(&h, "a").unwrap();
        h.state_mut().set_selection(&[i]);
        h.state_mut().run_action(Action::ReleaseCompound);
        h.run_steps(1);
        assert_eq!(h.state().sel_indices().len(), 2, "{}", h.state().ws.status);
        for i in h.state().sel_indices() {
            assert_eq!(h.state().ed.doc.edit_path(i).unwrap().len(), 1);
            assert!(!h.state().ed.doc.shapes[i].groups.is_empty());
        }
    }

    #[test]
    fn join_scrubs_two_ends_together() {
        let mut h = studio();
        let n = h.state().ed.doc.shapes.len();
        h.state_mut().set_tool(Tool::Join);
        h.run_steps(1);
        let (ea, sb) = (path(&h, "a")[0].anchors[1].p, path(&h, "b")[0].anchors[0].p);
        let pts = [screen(&h, ea), screen(&h, sb)];
        drag(&mut h, &pts);
        assert_eq!(h.state().ed.doc.shapes.len(), n - 1, "{}", h.state().ws.status);
        let joined = path(&h, "a");
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].anchors.len(), 4);
        assert!(find(&h, "b").is_none());
    }

    #[test]
    fn simplify_previews_and_cancels_or_keeps() {
        let mut h = studio();
        let i = find(&h, "wob").unwrap();
        h.state_mut().set_selection(&[i]);
        h.state_mut().run_action(Action::SimplifyPath);
        h.run_steps(3);
        h.get_by_label("Auto-Simplify");
        let shown = count(&path(&h, "wob"));
        assert!(shown < 41, "the preview is on the canvas ({shown})");
        // Escape: as it was, no undo step.
        let undo = h.state().ed.undo.len();
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().layout.simplify_dialog.is_none());
        assert_eq!(count(&path(&h, "wob")), 41);
        assert_eq!(h.state().ed.undo.len(), undo);
        // Again, all the way to the fewest points, and OK.
        h.state_mut().run_action(Action::SimplifyPath);
        h.run_steps(2);
        if let Some(d) = &mut h.state_mut().layout.simplify_dialog {
            d.level = 0.0;
            d.auto = false;
        }
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().layout.simplify_dialog.is_none());
        let kept = count(&path(&h, "wob"));
        assert!(kept <= shown, "{kept} vs {shown}");
        assert_eq!(h.state().ed.undo.len(), undo + 1);
    }

    #[test]
    fn clean_up_takes_out_the_speck() {
        let mut h = studio();
        assert!(find(&h, "speck").is_some());
        h.state_mut().run_action(Action::CleanUp);
        h.run_steps(3);
        h.get_by_label("(1)");
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(find(&h, "speck").is_none(), "{}", h.state().ws.status);
        assert!(h.state().layout.cleanup_dialog.is_none());
        assert!(
            h.state().ws.status.contains("1 tiny object"),
            "{}",
            h.state().ws.status
        );
    }

    #[test]
    fn agents_can_simplify_and_clean_up() {
        let mut h = studio();
        let s = h.state_mut();
        let r = s.run_tool("clean_up", &serde_json::json!({ "dry_run": true }));
        assert!(!r.is_error);
        let n = s.ed.doc.shapes.len();
        let r = s.run_tool("clean_up", &serde_json::json!({}));
        assert!(!r.is_error);
        assert_eq!(s.ed.doc.shapes.len(), n - 1);
        let name = s.ed.names[s
            .ed.doc
            .shapes
            .iter()
            .position(|x| x.id.starts_with("wob"))
            .unwrap()]
        .clone();
        let r = s.run_tool("simplify", &serde_json::json!({ "objects": [name] }));
        assert!(!r.is_error);
        let i = s
            .ed.doc
            .shapes
            .iter()
            .position(|x| x.id.starts_with("wob"))
            .unwrap();
        assert!(count(&s.ed.doc.edit_path(i).unwrap()) < 41);
    }
}
