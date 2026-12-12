//! The picture a lesson will be drawn over, shown on the canvas as soon as
//! the teacher has it. The lesson is drafted out of sight, which takes a
//! while (longer when a draft has to be put right), and till its first step
//! imports the picture there was nothing to see.
//!
//! It's drawn faded where the import will put it, and it's not in the
//! document: nothing to undo, save, sew or click. It goes when the lesson
//! imports the picture itself, when a lesson is over, or when the teacher's
//! turn ends without one.

use super::*;
use crate::reference_images::{ImportError, Pixels};
use std::path::Path;
use std::sync::mpsc;

type Loaded = Result<(Arc<str>, Pixels), ImportError>;

pub(crate) struct Early {
    /// The document it's for (its recovery number).
    rec: u32,
    /// A lesson has opened since: the picture goes with it.
    lesson: bool,
    picture: Picture,
}

enum Picture {
    Reading(mpsc::Receiver<Loaded>),
    /// Its data, and its half width and height (design units).
    Ready(Arc<str>, [f64; 2]),
}

impl Studio {
    /// The teacher has a picture for the document `rec`: read off the
    /// window's thread, then shown.
    pub(super) fn show_early(&mut self, path: &Path, rec: u32) {
        let teaching = self.agent_tab().is_some_and(|i| self.agent_role(i) == crate::agent::Role::Teacher);
        if !teaching || self.teach.is_open() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (path, ctx) = (path.to_path_buf(), self.egui_ctx.clone());
        let started = std::thread::Builder::new().name("zigzag-lesson-picture".into()).spawn(move || {
            let _ = tx.send(crate::reference_images::import(&path));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
        if started.is_ok() {
            self.teach.early = Some(Early { rec, lesson: false, picture: Picture::Reading(rx) });
        }
    }

    /// Each frame: take in the picture once it's read, and let it go when
    /// there's no lesson for it to come before.
    pub(crate) fn early_tick(&mut self, ctx: &egui::Context) {
        let open = self.teach.is_open();
        let working = self.agent_tab().is_some();
        let Some(early) = &mut self.teach.early else { return };
        early.lesson |= open;
        let over = if early.lesson { !open } else { !working };
        let rec = early.rec;
        if over || self.tab_of(rec).is_none() {
            self.teach.early = None;
            return;
        }
        let Some(Early { picture, .. }) = &mut self.teach.early else { return };
        let Picture::Reading(rx) = picture else { return };
        match rx.try_recv() {
            Ok(Ok((source, pixels))) => {
                let [w, h] = pixels.original_size.map(f64::from);
                let k = reference::FRAME_MM * 10.0 / w.max(h) / 2.0;
                *picture = Picture::Ready(source.clone(), [w * k, h * k]);
                self.images.keep(ctx, &source, pixels);
            }
            // (The lesson says what's wrong with a picture it can't import.)
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => self.teach.early = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// The picture to draw on the canvas in front, and its half size. Not
    /// where the same picture is in the document already (from a lesson
    /// before this one).
    pub(crate) fn early_picture(&self) -> Option<(Arc<str>, [f64; 2])> {
        let early = self.teach.early.as_ref().filter(|a| a.rec == self.session.rec)?;
        let Picture::Ready(source, half) = &early.picture else { return None };
        (!self.image_placements().iter().any(|i| !i.hidden && i.source.source == *source)).then(|| (source.clone(), *half))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{harness, play, teach};
    use super::*;
    use crate::agent::Role;
    use egui_kittest::Harness;
    use serde_json::json;

    /// A red picture, wider than tall, kept at a path of its own.
    fn picture() -> std::path::PathBuf {
        let r = vectorcraft_trace::Raster::from_fn(200, 100, |x, y| {
            if (40..160).contains(&x) && (20..80).contains(&y) { [200, 20, 20, 255] } else { [255, 255, 255, 255] }
        });
        let path = std::env::temp_dir().join(format!("zigzag-early-{}.png", crate::history::new_id()));
        std::fs::write(&path, r.encode_png()).unwrap();
        path
    }

    fn teaching() -> Harness<'static, Studio> {
        let mut h = harness();
        let ctx = h.ctx.clone();
        let s = h.state_mut();
        s.egui_ctx = Some(ctx);
        s.set_document(Document::empty());
        s.agent.role = Role::Teacher;
        s.agent.start_fake_run();
        h.run_steps(3);
        h
    }

    fn until_shown(h: &mut Harness<'static, Studio>) {
        for _ in 0..500 {
            h.run_steps(1);
            if h.state().early_picture().is_some() {
                h.run_steps(1);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        panic!("the picture never showed");
    }

    #[test]
    fn the_picture_shows_while_the_lesson_is_written_and_the_import_lands_on_it() {
        let path = picture();
        let mut h = teaching();
        let before = h.state().ed.undo.len();
        assert!(!h.state_mut().run_tool("reference_shapes", &json!({ "path": path })).is_error);
        until_shown(&mut h);
        let s = h.state();
        let (source, half) = s.early_picture().unwrap();
        assert_eq!(half, [400.0, 200.0], "80 mm on its longer side");
        assert!(s.images.ready(&source).is_some(), "drawn");
        // On the canvas alone: the document has nothing new in it.
        assert!(s.image_placements().is_empty() && s.ed.doc.shapes.is_empty());
        assert_eq!(s.ed.undo.len(), before);
        // The lesson's own picture takes its place, in the same spot.
        teach(&mut h, json!({ "steps": [{ "say": "The picture.", "do": [{ "menu": "File > Import Reference Image…", "file": path }] }] }));
        play(&mut h, 4000);
        let s = h.state();
        assert!(s.teach.finished(), "{:?}", s.teach.failure());
        assert!(s.teach.early.is_none() && s.early_picture().is_none());
        let b = s.image_placements()[0].bounds();
        assert!((b.max.x - 400.0).abs() < 1.0 && (b.max.y - 200.0).abs() < 1.0 && (b.min.x + 400.0).abs() < 1.0, "{b:?}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_picture_goes_when_the_turn_ends_without_a_lesson() {
        let path = picture();
        let mut h = teaching();
        assert!(!h.state_mut().run_tool("reference_shapes", &json!({ "path": path })).is_error);
        until_shown(&mut h);
        h.state_mut().agent.stop();
        h.run_steps(2);
        assert!(h.state().teach.early.is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn only_a_teachers_picture_is_shown() {
        let path = picture();
        let mut h = teaching();
        h.state_mut().agent.role = Role::Work;
        assert!(!h.state_mut().run_tool("reference_shapes", &json!({ "path": path })).is_error);
        h.run_steps(2);
        assert!(h.state().teach.early.is_none());
        let _ = std::fs::remove_file(path);
    }
}
