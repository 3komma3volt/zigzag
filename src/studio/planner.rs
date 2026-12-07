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
use std::sync::mpsc::{self, Receiver, Sender};
use zigzag::checks::{self, Issue};
use zigzag::design::{Design, PlanCache, PlanOptions};
use zigzag::svg::Shape;

/// A plan slower than this (ms) moves planning to the worker. Under this,
/// a plan fits in a frame beside drawing it; over it, every edit (each
/// keystroke, each slider step) would stall the UI for that long.
pub const SLOW_MS: f64 = 12.0;

/// In the Shapes view, where no stitches show (see `shapes_view`), how
/// long after an edit they're planned, seconds: another edit by then, and
/// it's that long after that one.
pub const PAUSE: f64 = 0.4;

struct Job {
    generation: u64,
    name: String,
    shapes: Vec<Shape>,
    opt: PlanOptions,
    hoop: (f64, f64),
    /// The cloth's color, for what a thread in the open lies on.
    cloth: [u8; 3],
}

struct Done {
    generation: u64,
    /// The plan, or what went wrong (an internal error: the last plan stays).
    result: Result<(Design, Vec<Issue>), String>,
    ms: f64,
}

/// What a caught panic said.
pub(crate) fn panic_text(e: &Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>()
        .cloned()
        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "internal error".into())
}

#[derive(Default)]
pub struct Planner {
    jobs: Option<Sender<Job>>,
    done: Option<Receiver<Done>>,
    /// The generation of the newest request (results from older ones are dropped).
    generation: u64,
    /// A request is out and not back yet.
    pub pending: bool,
    /// `pending`, but not asked for yet: an edit's plan waiting for a
    /// pause (see [`PAUSE`]), and when that's over, by the window's clock.
    held: Option<f64>,
    /// The last plan was slow: plan in the background from now on.
    pub slow: bool,
    /// The last plan asked of the worker failed: what's shown (and
    /// checked) is from before the edit it was for.
    pub failed: bool,
    /// In tests: go by how long plans take, as the app does. Otherwise a
    /// test's plans are made here, where it reads them straight away,
    /// unless it sets `slow` itself: a debug build on a busy machine is
    /// slow at random, and the plan would still be with the worker.
    #[cfg(test)]
    pub timed: bool,
}

impl Planner {
    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (done_tx, done_rx) = mpsc::channel::<Done>();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("stitch-planner".into())
            .spawn(move || {
                let mut cache = PlanCache::default();
                while let Ok(mut job) = job_rx.recv() {
                    // Only the newest request is worth planning.
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let t = std::time::Instant::now();
                    let result = zigzag::design::caught(|| {
                        let design = zigzag::design::plan_cached(
                            &job.name,
                            &job.shapes,
                            &job.opt,
                            &mut cache,
                        );
                        let issues = checks::check(&job.shapes, &design, &job.opt, Some(job.hoop), job.cloth);
                        (design, issues)
                    })
                    .map_err(|e| panic_text(&e));
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    if done_tx
                        .send(Done {
                            generation: job.generation,
                            result,
                            ms,
                        })
                        .is_err()
                    {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .ok();
        self.jobs = Some(job_tx);
        self.done = Some(done_rx);
    }

    /// A plan took `ms`: a slow one sends the next ones to the worker.
    pub fn took(&mut self, ms: f64) {
        #[cfg(test)]
        if !self.timed {
            self.slow = false;
            return;
        }
        self.slow = ms > SLOW_MS;
    }

    /// The next plan may be slow, however quick the last one was (the
    /// text has a new font, say): it's the worker's.
    pub fn expect_slow(&mut self) {
        #[cfg(test)]
        if !self.timed {
            return;
        }
        self.slow = true;
    }

    /// A document came to the front: whether its plans are slow.
    pub fn entered(&mut self, slow: bool) {
        #[cfg(test)]
        if !self.timed {
            return;
        }
        self.slow = slow;
    }

    /// A synchronous plan was just made: anything still out is stale.
    pub fn superseded(&mut self) {
        self.generation += 1;
        self.pending = false;
        self.held = None;
    }
}

impl Studio {
    /// Plan the stitches for the document as it is now: right away, or (for
    /// a big design) on the worker, the current plan staying until it's done.
    /// With no stitches on show, it's once editing pauses: until then it's
    /// as if it were with the worker, so whatever needs the stitches (an
    /// export, an agent) waits for them or plans them as it would then.
    pub fn plan_changes(&mut self, ctx: &egui::Context) {
        // (A photo's rows are sewn anew on the worker, whatever the last
        // plan took: one brought in, undone or pasted since isn't sewn here.)
        if self.has_photo() {
            self.planner.expect_slow();
        }
        if self.stitches_can_wait() {
            // (A plan that's out is of the document before this edit.)
            self.planner.generation += 1;
            self.planner.pending = true;
            self.planner.held = Some(ctx.input(|i| i.time) + PAUSE);
            self.names = self.doc.object_names();
            self.dirty = false;
            return;
        }
        self.ask_for_plan(ctx);
    }

    /// Each frame: ask for the plan that's been waiting for a pause in
    /// editing, once there's been one, or something needs it.
    pub(crate) fn tick_held_plan(&mut self, ctx: &egui::Context) {
        let Some(at) = self.planner.held else { return };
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
        if self.planner.held.is_none() {
            return;
        }
        if self.planner.slow {
            self.planner.held = Some(f64::NEG_INFINITY);
        } else {
            self.replan();
        }
    }

    fn ask_for_plan(&mut self, ctx: &egui::Context) {
        self.planner.held = None;
        if !self.planner.slow {
            self.replan();
            return;
        }
        if self.planner.jobs.is_none() {
            self.planner.start(ctx);
        }
        self.planner.generation += 1;
        let job = Job {
            generation: self.planner.generation,
            name: self.doc.name.clone(),
            shapes: self.doc.shapes.clone(),
            opt: self.doc.plan_options(),
            hoop: self.hoop_dims(),
            cloth: self.doc.settings.cloth,
        };
        let sent = self
            .planner
            .jobs
            .as_ref()
            .is_some_and(|tx| tx.send(job).is_ok());
        if !sent {
            // No worker after all: plan here.
            self.planner.jobs = None;
            self.replan();
            return;
        }
        // Names are cheap, and the lists show them straight away.
        self.names = self.doc.object_names();
        self.planner.pending = true;
        self.dirty = false;
    }

    /// Bring the plan up to date with the document, here and now: before
    /// the stitches are written out, sent to the machine or read by an
    /// agent. (Otherwise an edit still with the worker, or made this
    /// frame, would be missing from them.)
    pub fn plan_now(&mut self) {
        // (A plan with stitches taken out for show isn't one to sew.)
        if self.dirty || self.planner.pending || self.plan_cut {
            self.replan();
        }
    }

    /// Take in a plan the worker finished (if it's still the newest).
    pub fn take_plan(&mut self) {
        let Some(rx) = &self.planner.done else {
            return;
        };
        let mut newest = None;
        let gone = loop {
            match rx.try_recv() {
                Ok(d) if d.generation == self.planner.generation => newest = Some(d),
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if gone {
            // The worker ended (it can't have, short of running out of
            // memory): what it was asked for is planned again, by a new
            // one or here, rather than waited for for good.
            self.planner.jobs = None;
            self.planner.done = None;
            if self.planner.pending {
                self.planner.pending = false;
                self.dirty = true;
            }
        }
        let Some(d) = newest else {
            return;
        };
        self.planner.pending = false;
        // Edited since it was asked for (this frame, before this): it's the
        // plan of a document that's gone, its objects numbered as that one's
        // were. The plan asked for next takes its place.
        if self.dirty {
            return;
        }
        self.planner.failed = d.result.is_err();
        let (design, issues) = match d.result {
            Ok(x) => x,
            Err(e) => {
                self.status = zigzag::tr!("Couldn't update the stitches ({error}); showing the last plan.", error = e);
                return;
            }
        };
        let was = self.design.stitch_count();
        self.design = design;
        self.issues = issues;
        self.follow_plan(was);
        self.plan_ms = d.ms;
        self.planner.took(d.ms);
        if self.has_photo() {
            self.planner.expect_slow();
        }
        self.replans += 1;
        self.plan_cut = false;
        self.hide_planned_text();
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
            if !h.state().planner.pending {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the worker never answered");
    }

    #[test]
    fn a_plan_made_here_puts_an_earlier_failure_behind_it() {
        let mut h = studio();
        h.state_mut().planner.failed = true;
        h.state_mut().replan();
        assert!(!h.state().planner.failed);
    }

    #[test]
    fn another_document_has_nothing_of_the_last_ones_plan() {
        let mut h = studio();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        s.planner.slow = true;
        s.plan_changes(&ctx);
        assert!(s.planner.pending);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="9" height="9"/></svg>"#;
        s.set_document(zigzag::document::Document::from_svg(svg, "t", None).unwrap());
        assert!(!s.planner.pending && s.design.blocks.is_empty() && s.issues.is_empty());
        // (What the worker was asked for isn't taken when it comes.)
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.run_steps(1);
        }
        assert!(h.state().plan_is_current());
        assert_eq!(h.state().design.per_shape.len(), 1);
    }

    #[test]
    fn a_slow_design_plans_on_the_worker() {
        let mut h = studio();
        let before = h.state().design.stitch_count();
        // Pretend the last plan was slow: the next edit goes to the worker.
        h.state_mut().planner.slow = true;
        let sun = h.state().names.iter().position(|n| n == "sun").unwrap();
        h.state_mut().doc.shapes[sun].params.kind = Some(zigzag::params::Kind::Skip);
        h.state_mut().dirty = true;
        h.run_steps(1);
        assert!(h.state().planner.pending, "planning in the background");
        assert_eq!(
            h.state().design.stitch_count(),
            before,
            "the old plan shows meanwhile"
        );
        wait(&mut h);
        assert_ne!(
            h.state().design.stitch_count(),
            before,
            "the new plan arrived"
        );
        // A plan made here meanwhile wins over a stale one still out.
        h.state_mut().planner.slow = true;
        h.state_mut().doc.shapes[sun].params.kind = Some(zigzag::params::Kind::Fill);
        h.state_mut().dirty = true;
        h.run_steps(1);
        assert!(h.state().planner.pending);
        h.state_mut().replan();
        let now = h.state().design.stitch_count();
        assert!(!h.state().planner.pending);
        std::thread::sleep(std::time::Duration::from_millis(200));
        h.run_steps(2);
        assert_eq!(
            h.state().design.stitch_count(),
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
        assert!(h.state().design.stitch_count() > 0, "the badge, planned here");
        h.state_mut().planner.timed = true;
        let path = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/bench-grid.svg"
        ));
        let doc = zigzag::document::Document::open(&path).unwrap();
        h.state_mut().set_document(doc);
        assert!(h.state().heavy_to_plan());
        assert_eq!(h.state().design.stitch_count(), 0, "not the badge's stitches");
        h.run_steps(1);
        assert!(h.state().planner.pending, "with the worker");
        wait(&mut h);
        assert!(h.state().design.stitch_count() > 0, "the plan arrived");
        assert!(!h.state().dirty);
        // A small one is still planned here, at once.
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="20" height="20" fill="#c0392b"/></svg>"##;
        let doc = zigzag::document::Document::from_svg(small, "small", None).unwrap();
        h.state_mut().planner.slow = false;
        h.state_mut().set_document(doc);
        assert!(!h.state().heavy_to_plan());
        h.run_steps(1);
        assert!(!h.state().planner.pending);
        assert!(h.state().design.stitch_count() > 0);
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
        let square = h.state().design.stitch_count();
        let png = vectorcraft_trace::Raster::from_fn(60, 40, |x, _| {
            let v = if x < 30 { 20 } else { 235 };
            [v, v, v, 255]
        })
        .encode_png();
        let picture = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let said = zigzag::photo::FlashOptions::default().params();
        let photo = h.state_mut().doc.add_photo(picture.into(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        h.state_mut().dirty = true;
        h.run_steps(1);
        wait(&mut h);
        let sewn = h.state().design.stitch_count() - square;
        assert!(sewn > 1000, "{sewn}");
        let uid = h.state().doc.shapes[photo].uid;
        // With the square selected too: it's made manual stitches as ever.
        h.state_mut().set_selection(&[0, photo]);
        h.state_mut().set_kind_selected(Kind::Manual);
        h.run_steps(1);
        wait(&mut h);
        {
            let s = h.state();
            assert!(s.status.starts_with("Made manual stitches"), "{}", s.status);
            let at = s.doc.shapes.iter().position(|x| x.uid == uid).expect("the same object");
            assert_eq!(at, photo);
            let made = &s.doc.shapes[at];
            assert_eq!(made.params.kind, Some(Kind::Manual));
            assert!(made.photo.is_none(), "its picture is let go");
            assert!(matches!(made.geometry, Geometry::Stroke { .. }));
            assert_eq!(made.color, [0x1d, 0x22, 0x38]);
            assert_eq!(s.doc.shapes[0].params.kind, Some(Kind::Manual));
            assert!(matches!(s.doc.shapes[0].geometry, Geometry::Fill { .. }));
            assert_eq!(s.sel_indices(), vec![0, photo], "still selected");
            // The stitches it had (the square's fill gone: its outline's
            // corners now).
            let now = s.design.stitch_count();
            assert!(now >= sewn && now < sewn + 12, "{now} of {sewn}");
            assert!(!s.has_photo());
        }
        // One step back, it's the photo again.
        h.state_mut().pending_history = Some(crate::app::History::Undo);
        h.run_steps(2);
        wait(&mut h);
        let s = h.state();
        assert_eq!(s.doc.shapes[photo].params.kind, Some(Kind::Photo));
        assert!(s.doc.shapes[photo].photo.is_some());
        assert_eq!(s.design.stitch_count(), sewn + square);
    }

    #[test]
    fn a_photo_is_planned_on_the_worker() {
        use base64::Engine;
        let mut h = studio();
        h.state_mut().planner.timed = true;
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="20" height="20" fill="#c0392b"/></svg>"##;
        h.state_mut().planner.slow = false;
        h.state_mut().set_document(zigzag::document::Document::from_svg(small, "small", None).unwrap());
        h.run_steps(1);
        assert!(!h.state().planner.pending && !h.state().planner.slow);
        let square = h.state().design.stitch_count();
        let png = vectorcraft_trace::Raster::from_fn(60, 40, |x, _| {
            let v = (x * 4) as u8;
            [v, v, v, 255]
        })
        .encode_png();
        let picture = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        let said = zigzag::photo::FlashOptions::default().params();
        let photo = h.state_mut().doc.add_photo(picture.into(), (60., 40.), (0., 0.), &said, [0x1d, 0x22, 0x38]).unwrap();
        h.state_mut().dirty = true;
        h.run_steps(1);
        assert!(h.state().planner.pending, "with the worker");
        assert_eq!(h.state().design.stitch_count(), square, "the last plan shows meanwhile");
        wait(&mut h);
        let sewn = h.state().design.stitch_count();
        assert!(sewn > square + 1000, "{sewn}");
        // Something else changed: a quick plan, the photo's rows kept.
        // Then its rows further apart: the worker's again.
        for change in 0..2 {
            let s = h.state_mut();
            if change == 0 {
                s.doc.shapes[0].color = [0, 0, 200];
            } else {
                s.doc.shapes[photo].params.spacing = Some(3.2);
            }
            s.doc.sync().unwrap();
            s.dirty = true;
            h.run_steps(1);
            assert!(h.state().planner.pending, "change {change}");
            wait(&mut h);
        }
        assert!(h.state().design.stitch_count() < sewn);
    }

    /// A plan that comes back in the frame of an edit is of the document
    /// before it: it isn't shown (its objects are numbered as that one's).
    #[test]
    fn a_plan_that_arrives_after_an_edit_is_not_taken() {
        let mut h = studio();
        h.state_mut().planner.slow = true;
        h.state_mut().dirty = true;
        h.run_steps(1);
        assert!(h.state().planner.pending);
        // Let it finish, without a frame to take it in; then edit.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let replans = h.state().replans;
        h.state_mut().dirty = true;
        h.state_mut().take_plan();
        assert_eq!(h.state().replans, replans, "left where it was");
        wait(&mut h);
        assert!(!h.state().dirty && h.state().design.stitch_count() > 0);
    }
}
