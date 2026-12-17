//! Both previews use the lettering engine's layout, including its cap-height
//! scaling, shaping, tracking, and single-line and BX handling. Only the
//! selected family goes through the stitch planner.

use super::Key;
use eframe::egui::{self, ColorImage};
use std::sync::{Arc, Mutex, mpsc};
use zigzag::document::lettering::thumbnail::{self, Thumbnail as Outline};
use zigzag::document::{Document, Settings, TextSpec};
use zigzag::params::Params;
use zigzag::svg;

pub(super) struct Sample {
    pub spec: TextSpec,
    pub settings: Settings,
    pub params: Option<Params>,
}

impl Sample {
    pub fn document(&self) -> Option<Document> {
        let spec = &self.spec;
        if spec.text.trim().is_empty()
            || !svg::font_lacks(&spec.font, &spec.case.apply(&spec.text)).is_empty()
        {
            return None;
        }
        let mut doc = Document::empty();
        doc.settings = self.settings.clone();
        let i = doc.add_lettering(spec, (0.0, 0.0)).ok()?;
        if let Some(params) = &self.params {
            doc.shapes[i].params = params.clone();
            doc.shapes[i].params.kind = Some(spec.kind);
        }
        Some(doc)
    }
}

/// Keep only the current viewport's requests. Check it again after every
/// sample, so scrolling never leaves work queued for rows that went by.
struct Queue<Q> {
    waiting: std::collections::VecDeque<(Key, Q)>,
    // Rendering, or already sent to the UI but not collected yet.
    started: Vec<Key>,
}

pub(super) struct Worker<T, Q = Sample> {
    queue: Arc<Mutex<Queue<Q>>>,
    wake: mpsc::SyncSender<()>,
    receive: mpsc::Receiver<(Key, Option<T>)>,
}

impl<T: Send + 'static, Q: Send + std::panic::RefUnwindSafe + 'static> Worker<T, Q> {
    pub fn new(ctx: &egui::Context, render: fn(&Q) -> Option<T>) -> Self {
        let queue = Arc::new(Mutex::new(Queue::<Q> {
            waiting: Default::default(),
            started: Vec::new(),
        }));
        let jobs = queue.clone();
        let (wake, start) = mpsc::sync_channel(1);
        let (done, receive) = mpsc::channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("font-preview".into())
            .spawn(move || {
                while start.recv().is_ok() {
                    loop {
                        let (key, sample) = {
                            let mut work = jobs.lock().unwrap();
                            let Some(job) = work.waiting.pop_front() else {
                                break;
                            };
                            work.started.push(job.0);
                            job
                        };
                        let result = std::panic::catch_unwind(|| render(&sample)).ok().flatten();
                        if done.send((key, result)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            });
        Self {
            queue,
            wake,
            receive,
        }
    }

    pub fn schedule(&self, keys: impl Iterator<Item = Key>, make: impl Fn(Key) -> Q) {
        let mut work = self.queue.lock().unwrap();
        let mut previous = std::mem::take(&mut work.waiting);
        for key in keys {
            if work.started.contains(&key) {
                continue;
            }
            let job = previous
                .iter()
                .position(|(k, _)| *k == key)
                .and_then(|i| previous.remove(i))
                .unwrap_or_else(|| (key, make(key)));
            work.waiting.push_back(job);
        }
        if !work.waiting.is_empty() {
            let _ = self.wake.try_send(());
        }
    }

    pub fn take(&self) -> Option<(Key, Option<T>)> {
        let result = self.receive.try_recv().ok()?;
        self.queue
            .lock()
            .unwrap()
            .started
            .retain(|k| *k != result.0);
        Some(result)
    }

    #[cfg(test)]
    pub fn idle(&self) -> bool {
        let work = self.queue.lock().unwrap();
        work.started.is_empty() && work.waiting.is_empty()
    }
}

pub(super) fn plan(sample: &Sample) -> Option<zigzag::design::Design> {
    let design = sample.document()?.plan();
    (design.stitch_count() > 0).then_some(design)
}

pub(super) enum Pass {
    Flat(Box<Sample>),
    Thread(Arc<Outline>),
}

pub(super) struct Thumbnail {
    pub image: ColorImage,
    pub width_mm: f64,
    pub height_mm: f64,
    pub outline: Option<Arc<Outline>>,
}

pub(super) fn thumbnail(pass: &Pass) -> Option<Thumbnail> {
    let (outline, flat) = match pass {
        Pass::Flat(sample) => {
            let doc = sample.document()?;
            (Arc::new(thumbnail::render(&doc, &sample.spec)?), true)
        }
        Pass::Thread(t) => (t.clone(), false),
    };
    Some(Thumbnail {
        image: if flat {
            ColorImage::from_rgba_premultiplied(outline.size, outline.flat())
        } else {
            ColorImage::from_rgba_unmultiplied(outline.size, &outline.threaded())
        },
        width_mm: outline.width_mm,
        height_mm: outline.height_mm,
        outline: flat.then_some(outline),
    })
}
