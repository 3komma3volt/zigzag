//! Stitch planning off the UI thread, for designs big enough to need it.
//!
//! Small designs plan in a few milliseconds and stay synchronous (what you
//! see is always the plan of what's there). Once a plan takes longer than
//! [`SLOW_MS`], edits hand the work to a worker thread with its own
//! [`PlanCache`]: the canvas keeps showing the last plan (the status bar
//! says it's updating) and swaps the new one in when it's done. Only the
//! latest request matters: the worker skips any it's already behind on.
//! An agent's edit asked for a short answer is planned there too, its
//! answer sent once the plan is back (see `Studio::handle_mcp`); tools
//! that read the stitches plan here, since the agent reads the result.

use crate::app::Studio;
use eframe::egui;
use zigzag::editor::history::Asked;

pub use zigzag::editor::planner::{PAUSE, SLOW_MS, panic_text};

impl Studio {
    /// Plan the stitches for the document as it is now: right away, or (for
    /// a big design) on the worker, the current plan staying until it's done.
    /// With no stitches on show, it's once editing pauses: until then it's
    /// as if it were with the worker, so whatever needs the stitches (an
    /// export, an agent) waits for them or plans them as it would then.
    pub fn plan_changes(&mut self, ctx: &egui::Context) {
        // A photo or a couching fill may just have been added or changed,
        // however quick the last plan was.
        if self.has_photo() || self.ed.has_couching_fill() {
            self.ed.planner.expect_slow();
        }
        if self.stitches_can_wait() {
            // (A plan that's out is of the document before this edit.)
            self.ed.planner.hold(ctx.input(|i| i.time) + PAUSE);
            self.ed.names = self.ed.doc.object_names();
            self.ed.dirty = false;
            return;
        }
        self.ask_for_plan(ctx);
    }

    /// Each frame: ask for the plan that's been waiting for a pause in
    /// editing, once there's been one, or something needs it.
    pub(crate) fn tick_held_plan(&mut self, ctx: &egui::Context) {
        let Some(at) = self.ed.planner.held_until() else { return };
        let left = at - ctx.input(|i| i.time);
        if left > 0.0 && self.stitches_can_wait() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        } else {
            self.ask_for_plan(ctx);
        }
    }

    /// Don't wait for a pause in editing: the plan's made here if that's
    /// quick, else asked for in the next frame.
    pub(crate) fn hurry_plan(&mut self) {
        if !self.ed.planner.is_held() {
            return;
        }
        if self.ed.planner.slow {
            self.ed.planner.release();
        } else {
            self.replan();
        }
    }

    fn ask_for_plan(&mut self, ctx: &egui::Context) {
        // (The worker wakes the window when a plan is ready.)
        let wake = || -> zigzag::editor::planner::Wake {
            let ctx = ctx.clone();
            std::sync::Arc::new(move || ctx.request_repaint())
        };
        if let Asked::Here(planned) = self.ed.ask_for_plan(wake) {
            self.after_plan(planned);
        }
    }

    /// Bring the plan up to date with the document, here and now: before
    /// the stitches are written out, sent to the machine or read by an
    /// agent. (Otherwise an edit still with the worker, or made this
    /// frame, would be missing from them.)
    pub fn plan_now(&mut self) {
        self.tell_ws();
        self.ws.plan_now(&mut self.ed);
        self.after_ws();
    }

    /// Take in a plan the worker finished (if it's still the newest).
    pub fn take_plan(&mut self) {
        // A result from the preceding drop would replace the blocks already
        // split and restored for this drag. Release requests a fresh plan.
        if self.ws.drag.as_ref().is_some_and(|d| d.split) && self.ed.drag_preview.is_some() {
            return;
        }
        if let Some(planned) = self.ed.take_plan() {
            self.after_plan(planned);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;
    use egui_kittest::Harness;

    fn studio() -> Harness<'static, Studio> {
        let path =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 900.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(path), None),
            );
        h.run_steps(3);
        h
    }

    fn wait(h: &mut Harness<'_, Studio>) {
        for _ in 0..400 {
            h.run_steps(1);
            if !h.state().ed.planner.pending {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the worker never answered");
    }

    #[test]
    fn a_failed_plan_is_display_only_and_belongs_to_its_tab() {
        let mut h = studio();
        let s = h.state_mut();
        assert!(s.plan_is_current() && s.ed.design.stitch_count() > 0);
        s.ed.planner.failed = true;
        assert!(!s.plan_is_current());
        let path = std::env::temp_dir().join(format!("zigzag-failed-plan-{}.dst", std::process::id()));
        assert!(s.export_to("dst", &path).is_err());
        assert!(!path.exists());
        assert!(s.wlan_file(None, false).is_err());
        assert!(s.run_tool("check_design", &serde_json::json!({})).is_error);
        // (Still answered, to find what can't be planned.)
        let r = s.run_tool("get_design", &serde_json::json!({}));
        assert!(!r.is_error && format!("{r:?}").contains("plan_failed"), "{r:?}");

        s.new_tab();
        assert!(!s.ed.planner.failed);
        assert!(!s.tabs.list[0].plan_is_current());
        s.switch_tab(0);
        assert!(!s.plan_is_current());
        s.replan();
        assert!(s.plan_is_current());
        assert!(s.wlan_file(None, false).is_ok());
    }

    #[test]
    fn a_plan_made_here_puts_an_earlier_failure_behind_it() {
        let mut h = studio();
        h.state_mut().ed.planner.failed = true;
        h.state_mut().replan();
        assert!(!h.state().ed.planner.failed);
    }

    #[test]
    fn another_document_has_nothing_of_the_last_ones_plan() {
        let mut h = studio();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        s.ed.planner.slow = true;
        s.plan_changes(&ctx);
        assert!(s.ed.planner.pending);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="9" height="9"/></svg>"#;
        s.set_document(zigzag::document::Document::from_svg(svg, "t", None).unwrap());
        assert!(!s.ed.planner.pending && s.ed.design.blocks.is_empty() && s.ed.issues.is_empty());
        // (What the worker was asked for isn't taken when it comes.)
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.run_steps(1);
        }
        assert!(h.state().plan_is_current());
        assert_eq!(h.state().ed.design.per_shape.len(), 1);
    }

    #[test]
    fn a_slow_design_plans_on_the_worker() {
        let mut h = studio();
        let before = h.state().ed.design.stitch_count();
        // Pretend the last plan was slow: the next edit goes to the worker.
        h.state_mut().ed.planner.slow = true;
        let sun = h.state().ed.names.iter().position(|n| n == "sun").unwrap();
        h.state_mut().ed.doc.shapes[sun].params.kind = Some(zigzag::params::Kind::Skip);
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
        assert!(h.state().ed.planner.pending, "planning in the background");
        assert_eq!(
            h.state().ed.design.stitch_count(),
            before,
            "the old plan shows meanwhile"
        );
        wait(&mut h);
        assert_ne!(
            h.state().ed.design.stitch_count(),
            before,
            "the new plan arrived"
        );
        // A plan made here meanwhile wins over a stale one still out.
        h.state_mut().ed.planner.slow = true;
        h.state_mut().ed.doc.shapes[sun].params.kind = Some(zigzag::params::Kind::Fill);
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
        assert!(h.state().ed.planner.pending);
        h.state_mut().replan();
        let now = h.state().ed.design.stitch_count();
        assert!(!h.state().ed.planner.pending);
        std::thread::sleep(std::time::Duration::from_millis(200));
        h.run_steps(2);
        assert_eq!(
            h.state().ed.design.stitch_count(),
            now,
            "the stale result was dropped"
        );
    }

    /// A design with a lot in it is planned on the worker from the first
    /// plan: the window isn't held up while it opens, the last document's
    /// stitches aren't left showing, and the view fits the artwork.
    #[test]
    fn a_big_design_is_first_planned_on_the_worker() {
        let mut h = studio();
        assert!(h.state().ed.design.stitch_count() > 0, "the badge, planned here");
        h.state_mut().ed.planner.timed = true;
        let path = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/bench-grid.svg"
        ));
        let doc = zigzag::document::Document::open(&path).unwrap();
        h.state_mut().set_document(doc);
        assert!(h.state().heavy_to_plan());
        assert_eq!(h.state().ed.design.stitch_count(), 0, "not the badge's stitches");
        h.run_steps(1);
        assert!(h.state().ed.planner.pending, "with the worker");
        wait(&mut h);
        assert!(h.state().ed.design.stitch_count() > 0, "the plan arrived");
        assert!(!h.state().ed.dirty);
        // A small one is still planned here, at once.
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="20" height="20" fill="#c0392b"/></svg>"##;
        let doc = zigzag::document::Document::from_svg(small, "small", None).unwrap();
        h.state_mut().ed.planner.slow = false;
        h.state_mut().set_document(doc);
        assert!(!h.state().heavy_to_plan());
        h.run_steps(1);
        assert!(!h.state().ed.planner.pending);
        assert!(h.state().ed.design.stitch_count() > 0);
    }

    /// A photo's rows are sewn on the worker: when it's brought in, and
    /// when it's set otherwise after a plan that was quick (nothing of it
    /// had changed).
    /// Choosing Manual Stitches for a photo (the panel's tile, the menu,
    /// M) makes it its needle points, not its frame's four corners.
    #[test]
    fn a_photo_made_manual_stitches_keeps_the_stitches_it_had() {
        use base64::Engine;
        use zigzag::params::Kind;
        use zigzag::svg::Geometry;
        let mut h = studio();
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="60mm" viewBox="0 0 80 60"><rect x="62" y="5" width="10" height="10" fill="#c0392b"/></svg>"##;
        h.state_mut().set_document(zigzag::document::Document::from_svg(small, "small", None).unwrap());
        h.run_steps(1);
        wait(&mut h);
        let square = h.state().ed.design.stitch_count();
        let png = vectorcraft_trace::Raster::from_fn(60, 40, |x, _| {
            let v = if x < 30 { 20 } else { 235 };
            [v, v, v, 255]
        })
        .encode_png();
        let picture = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let said = zigzag::photo::FlashOptions::default().params();
        let photo = h.state_mut().ed.doc.add_photo(picture.into(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
        wait(&mut h);
        let sewn = h.state().ed.design.stitch_count() - square;
        assert!(sewn > 1000, "{sewn}");
        let uid = h.state().ed.doc.shapes[photo].uid;
        // With the square selected too: it's made manual stitches as ever.
        h.state_mut().set_selection(&[0, photo]);
        h.state_mut().set_kind_selected(Kind::Manual);
        h.run_steps(1);
        wait(&mut h);
        {
            let s = h.state();
            assert!(s.ws.status.starts_with("Made manual stitches"), "{}", s.ws.status);
            let at = s.ed.doc.shapes.iter().position(|x| x.uid == uid).expect("the same object");
            assert_eq!(at, photo);
            let made = &s.ed.doc.shapes[at];
            assert_eq!(made.params.kind, Some(Kind::Manual));
            assert!(made.photo.is_none(), "its picture is let go");
            assert!(matches!(made.geometry, Geometry::Stroke { .. }));
            assert_eq!(made.color, [0x1d, 0x22, 0x38]);
            assert_eq!(s.ed.doc.shapes[0].params.kind, Some(Kind::Manual));
            assert!(matches!(s.ed.doc.shapes[0].geometry, Geometry::Fill { .. }));
            assert_eq!(s.sel_indices(), vec![0, photo], "still selected");
            // The stitches it had (the square's fill gone: its outline's
            // corners now).
            let now = s.ed.design.stitch_count();
            assert!(now >= sewn && now < sewn + 12, "{now} of {sewn}");
            assert!(!s.has_photo());
        }
        // One step back, it's the photo again.
        h.state_mut().ed.pending_history = Some(crate::app::History::Undo);
        h.run_steps(2);
        wait(&mut h);
        let s = h.state();
        assert_eq!(s.ed.doc.shapes[photo].params.kind, Some(Kind::Photo));
        assert!(s.ed.doc.shapes[photo].photo.is_some());
        assert_eq!(s.ed.design.stitch_count(), sewn + square);
    }

    #[test]
    fn a_compound_couching_fill_uses_the_worker_on_open_and_on_edit() {
        let mut h = studio();
        h.state_mut().ed.planner.timed = true;
        let path: String = (0..64)
            .map(|k| format!("M{} {}h5v5h-5z ", k % 8 * 8, k / 8 * 8))
            .collect();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="80mm" viewBox="0 0 80 80"><path id="grid_couching_border=0_seq=zigzag" d="{path}"/></svg>"#);
        h.state_mut().set_document(zigzag::document::Document::from_svg(&svg, "grid", None).unwrap());
        assert!(h.state().heavy_to_plan());
        h.run_steps(1);
        assert!(h.state().ed.planner.pending);
        wait(&mut h);
        assert_eq!(h.state().ed.design.blocks.len(), 64);
        let s = h.state_mut();
        s.ed.planner.slow = false;
        s.ed.doc.shapes[0].params.width = Some(2.0);
        s.ed.dirty = true;
        h.run_steps(1);
        assert!(h.state().ed.planner.pending);
        wait(&mut h);
    }

    #[test]
    fn a_couching_fill_with_one_hole_uses_the_worker() {
        // (Two rings are enough for the yarn's way round to take a while.)
        let mut h = studio();
        h.state_mut().ed.planner.timed = true;
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path id="ring_couching_border=0_seq=zigzag" fill-rule="evenodd" d="M5 5h50v50h-50z M25 25h10v10h-10z"/></svg>"#;
        h.state_mut().set_document(zigzag::document::Document::from_svg(svg, "ring", None).unwrap());
        assert!(h.state().heavy_to_plan());
        h.run_steps(1);
        assert!(h.state().ed.planner.pending);
        wait(&mut h);
        assert_eq!(h.state().ed.design.blocks.len(), 1);
    }

    #[test]
    fn a_photo_is_planned_on_the_worker() {
        use base64::Engine;
        let mut h = studio();
        h.state_mut().ed.planner.timed = true;
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="20" height="20" fill="#c0392b"/></svg>"##;
        h.state_mut().ed.planner.slow = false;
        h.state_mut().set_document(zigzag::document::Document::from_svg(small, "small", None).unwrap());
        h.run_steps(1);
        assert!(!h.state().ed.planner.pending && !h.state().ed.planner.slow);
        let square = h.state().ed.design.stitch_count();
        let png = vectorcraft_trace::Raster::from_fn(60, 40, |x, _| {
            let v = (x * 4) as u8;
            [v, v, v, 255]
        })
        .encode_png();
        let picture = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let said = zigzag::photo::FlashOptions::default().params();
        let photo = h.state_mut().ed.doc.add_photo(picture.into(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
        assert!(h.state().ed.planner.pending, "with the worker");
        assert_eq!(h.state().ed.design.stitch_count(), square, "the last plan shows meanwhile");
        wait(&mut h);
        let sewn = h.state().ed.design.stitch_count();
        assert!(sewn > square + 1000, "{sewn}");
        // Something else changed: a quick plan, the photo's rows kept.
        // Then its rows further apart: the worker's again.
        for change in 0..2 {
            let s = h.state_mut();
            if change == 0 {
                s.ed.doc.shapes[0].color = [0, 0, 200];
            } else {
                s.ed.doc.shapes[photo].params.spacing = Some(3.2);
            }
            s.ed.doc.sync().unwrap();
            s.ed.dirty = true;
            h.run_steps(1);
            assert!(h.state().ed.planner.pending, "change {change}");
            wait(&mut h);
        }
        assert!(h.state().ed.design.stitch_count() < sewn);
    }

    /// A plan that comes back in the frame of an edit is of the document
    /// before it: it isn't shown (its objects are numbered as that one's).
    #[test]
    fn a_plan_that_arrives_after_an_edit_is_not_taken() {
        let mut h = studio();
        h.state_mut().ed.planner.slow = true;
        h.state_mut().ed.dirty = true;
        h.run_steps(1);
        assert!(h.state().ed.planner.pending);
        // Let it finish, without a frame to take it in; then edit.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let replans = h.state().ed.replans;
        h.state_mut().ed.dirty = true;
        h.state_mut().take_plan();
        assert_eq!(h.state().ed.replans, replans, "left where it was");
        wait(&mut h);
        assert!(!h.state().ed.dirty && h.state().ed.design.stitch_count() > 0);
    }
}
