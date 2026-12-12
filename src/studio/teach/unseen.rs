//! A lesson's video, made out of sight.
//!
//! A video of a lesson used to be made of the window itself: the lesson
//! was played again there, laid out for the video, and each frame of the
//! window taken as it went, which is a strange minute to sit through. Now
//! a copy of ZigZag with no window makes it (as one rehearses an agent's
//! lesson: see [`super::rehearse`]): it's handed the design as it was
//! before the lesson's first step, the settings, the panels and the
//! window's size; plays the lesson there; draws each frame on the GPU
//! into a picture of its own; and writes the video. The window the person
//! is at shows only how far along it is, and stays theirs meanwhile.
//!
//! What can't be made this way is made in the window as before: a lesson
//! with a step a hidden copy doesn't do (the person's files, the agent),
//! a computer whose GPU can't be drawn on without a window.

use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `zigzag-studio --film <folder>`: make the video the folder describes.
pub const FLAG: &str = "--film";

const PROGRESS: &str = "progress.json";
const RESULT: &str = "result.json";
/// The longest one is given, start to finish.
const LIMIT: Duration = Duration::from_secs(900);
/// How soon a copy that can't make the video out of sight says so for it
/// to be made in the window instead (it finds it has no GPU as it starts).
const SOON: Duration = Duration::from_secs(10);

/// How a video made out of sight ended, if not well.
#[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
enum End {
    /// A step of the lesson couldn't be shown.
    Step(String),
    /// It can't be made out of sight, but may be in the window.
    Window(String),
    Error(String),
}

/// A video being made out of sight: the copy of ZigZag making it, and how
/// far along it says it is.
pub(crate) struct Making {
    child: std::process::Child,
    dir: PathBuf,
    /// Where the copy writes it, and where it's wanted.
    made: PathBuf,
    to: PathBuf,
    began: Instant,
    read: Instant,
    /// How much of it is made, of 1; the step it's at, and of how many.
    pub(crate) done: f32,
    pub(crate) step: (usize, usize),
    /// When it was first heard from, and how far along it was.
    first: Option<(Instant, f32)>,
    /// Seconds still to go, as last worked out, and when.
    left: Option<(f32, Instant)>,
    /// It's of the lesson with the teacher's mistakes put right, which
    /// has never been played: if a step of it can't be shown, the video
    /// is made of the lesson as it was shown.
    fixed: bool,
}

impl Drop for Making {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::env::var_os("ZIGZAG_REHEARSAL_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

impl Making {
    /// How far along the copy says it is: read from its folder.
    fn read(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.read) < Duration::from_millis(150) {
            return;
        }
        self.read = now;
        let Some(v) = std::fs::read(self.dir.join(PROGRESS)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            return;
        };
        let done = (v["done"].as_f64().unwrap_or(0.0) as f32).clamp(0.0, 1.0);
        self.step = (v["at"].as_u64().unwrap_or(0) as usize, v["of"].as_u64().unwrap_or(0) as usize);
        // (Never back: a bar that goes back says something went wrong.)
        self.done = self.done.max(done);
        let (t0, p0) = *self.first.get_or_insert((now, self.done));
        // What's left, at the rate it has gone since it was first heard
        // from (starting up is behind it by then); eased from what was
        // said before, so the figure doesn't jump about.
        let gone = now.duration_since(t0).as_secs_f32();
        if gone > 1.5 && self.done - p0 > 0.04 {
            let fresh = gone * (1.0 - self.done) / (self.done - p0);
            self.left = Some(match self.left {
                Some((was, at)) => {
                    let was = (was - now.duration_since(at).as_secs_f32()).max(0.0);
                    (was + (fresh - was) * 0.25, now)
                }
                None => (fresh, now),
            });
        }
    }

    /// About how long it still has to go, in words, once that's known.
    pub(crate) fn left(&self) -> Option<String> {
        let (left, at) = self.left?;
        Some(left_words((left - at.elapsed().as_secs_f32()).max(0.0)))
    }
}

/// `secs` still to go, as it's said: no finer than can be known.
fn left_words(secs: f32) -> String {
    if secs < 8.0 {
        tr("A few seconds left").to_string()
    } else if secs < 52.0 {
        tr!("About {n} seconds left", n = ((secs / 5.0).round() as u32 * 5).max(10))
    } else if secs < 90.0 {
        tr("About a minute left").to_string()
    } else {
        tr!("About {n} minutes left", n = (secs / 60.0).round() as u32)
    }
}

impl Studio {
    /// Have the open lesson's video made out of sight, for `path`. False:
    /// it can't be (see the module's notes), and nothing was started.
    pub(super) fn film_unseen(&mut self, path: &Path) -> bool {
        self.film_unseen_of(path, false)
    }

    /// The same; `as_shown`: of the lesson as it was shown, the teacher's
    /// mistakes and their fixes included.
    fn film_unseen_of(&mut self, path: &Path, as_shown: bool) -> bool {
        if cfg!(not(feature = "wgpu"))
            || rehearse::on()
            || self.capture.is_some()
            || self.teach.away
            || self.teach.making.is_some()
        {
            return false;
        }
        let Some(run) = &self.teach.open else { return false };
        // Only a lesson a hidden copy can carry out, all of it, and whose
        // steps are there as they were given.
        if rehearse::rehearsable(run.lesson.clone()).1.is_some() || run.lesson.steps.iter().any(|s| !s.given.is_object())
        {
            return false;
        }
        // From the start: the design as it was before the first step.
        // (`Before::selected` stores shape UIDs; `copy_state` expects shape indices.)
        let (doc, tool, selection) = match run.before.first() {
            Some((0, b)) => (
                &b.doc,
                b.tool,
                b.selected
                    .iter()
                    .filter_map(|u| b.doc.shapes.iter().position(|s| s.uid == *u))
                    .collect(),
            ),
            Some(_) => return false,
            None if run.at == 0 && !matches!(run.state, State::Acting(_)) => (&self.ed.doc, self.ws.tool, self.sel_indices()),
            None => return false,
        };
        let Some(ctx) = self.egui_ctx.clone() else { return false };
        // (Without the steps that had nothing to do when they were
        // shown: a video is of what there was to see.)
        let (steps, took, fixed) = run.film_steps(as_shown);
        let lesson = serde_json::json!({
            "title": run.lesson.title,
            "video_title": run.lesson.video_title,
            "steps": steps,
        });
        let (to, _) = crate::film::encoder_for(path);
        let ext = to.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
        let mut state = self.copy_state(doc, tool, &selection, &lesson, ctx.content_rect().size());
        if let Some((0, start)) = run.before.first() {
            state["controls"] = start.controls.clone();
        }
        // (The view as it was before the lesson drew in on anything.)
        let view = run.own_view.unwrap_or(self.ws.view);
        state["view"] = serde_json::json!([view.center.x, view.center.y, view.scale]);
        state["film"] = serde_json::json!({
            "ext": ext,
            "took": took,
            "pixels": ctx.native_pixels_per_point().unwrap_or(1.0),
            "dark": ctx.theme() == egui::Theme::Dark,
        });
        let Ok(dir) = self.copy_folder("video", doc, state) else { return false };
        let Ok(child) = self.copy_spawn(FLAG, &dir) else {
            let _ = std::fs::remove_dir_all(&dir);
            return false;
        };
        let now = Instant::now();
        self.teach.making = Some(Making {
            child,
            made: dir.join("video").with_extension(ext),
            dir,
            to,
            began: now,
            read: now,
            done: 0.0,
            step: (0, 0),
            first: None,
            left: None,
            fixed,
        });
        self.ws.status = tr("Making the lesson's video…").to_string();
        ctx.request_repaint();
        true
    }

    /// The video being made out of sight is given up.
    pub(crate) fn film_unseen_cancel(&mut self) {
        if self.teach.making.take().is_some() {
            self.ws.status = tr("The lesson's video wasn't saved.").to_string();
        }
    }

    /// Each tick of the app: how far along the video is; and once the
    /// copy making it is done, the video put where it was asked for.
    pub(crate) fn film_unseen_poll(&mut self, ctx: &egui::Context) {
        let Some(m) = &mut self.teach.making else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        m.read();
        match m.child.try_wait() {
            Ok(None) if m.began.elapsed() < LIMIT + Duration::from_secs(30) => return,
            _ => {}
        }
        let m = self.teach.making.take().unwrap();
        let said = std::fs::read(m.dir.join(RESULT)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let said = said.unwrap_or(Value::Null);
        let failed = |e: String| tr!("Couldn't save the lesson's video: {error}", error = e);
        // (The lesson with its mistakes put right couldn't be played:
        // the video is made of the lesson as it was shown.)
        if said["ok"] != true && said["step"].is_string() && m.fixed {
            let to = m.to.clone();
            drop(m);
            if !self.film_unseen_of(&to, true) {
                self.ws.status = tr("A step couldn't be shown, so no video was saved.").to_string();
            }
            return;
        }
        if said["ok"] == true {
            // (Onto another disk it's copied, under a name of its own
            // until it's whole: what was there before is only replaced
            // by the video. The folder goes either way.)
            let moved = std::fs::rename(&m.made, &m.to).or_else(|_| {
                let name = m.to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let part = m.to.with_file_name(format!(".{name}.part"));
                let r = std::fs::copy(&m.made, &part).and_then(|_| std::fs::rename(&part, &m.to));
                if r.is_err() {
                    let _ = std::fs::remove_file(&part);
                }
                r
            });
            self.ws.status = match moved {
                Ok(()) => tr!("Saved the lesson's video: {file}", file = m.to.display()),
                Err(e) => failed(e.to_string()),
            };
        } else if said["step"].is_string() {
            self.ws.status = tr("A step couldn't be shown, so no video was saved.").to_string();
        } else if let Some(why) = said["window"].as_str() {
            // It can't be made out of sight here: in the window, then,
            // if that's found out at once. Well into it, the window has
            // been the person's since they asked, and isn't taken from
            // them now: they're told, and can ask again.
            let to = m.to.clone();
            let soon = m.began.elapsed() < SOON;
            drop(m);
            if soon {
                eprintln!("lesson video: {why}; made in the window instead");
                self.teach_film_here(to);
            }
            if self.teach.film.is_none() {
                self.ws.status = failed(why.to_string());
            }
        } else {
            let why = said["error"].as_str().unwrap_or("the copy of ZigZag making it stopped");
            self.ws.status = failed(why.to_string());
        }
    }
}

/// The copy's whole run: `dir` is the folder it was started with. How it
/// went is left there for the ZigZag that started it.
pub fn run(dir: &Path) -> i32 {
    rehearse::begin(dir);
    let said = match film_in(dir) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(End::Step(why)) => serde_json::json!({ "step": why }),
        Err(End::Window(why)) => serde_json::json!({ "window": why }),
        Err(End::Error(why)) => serde_json::json!({ "error": why }),
    };
    if said["ok"] != true {
        eprintln!("lesson video: {said}");
    }
    if put(dir, RESULT, &said) { 0 } else { 4 }
}

/// `v` written to `name` in `dir`, whole or not at all.
fn put(dir: &Path, name: &str, v: &Value) -> bool {
    let part = dir.join(format!("{name}.part"));
    std::fs::write(&part, v.to_string()).and_then(|()| std::fs::rename(&part, dir.join(name))).is_ok()
}

#[cfg(not(feature = "wgpu"))]
fn film_in(_: &Path) -> Result<(), End> {
    Err(End::Window("this ZigZag draws with OpenGL alone".into()))
}

#[cfg(feature = "wgpu")]
fn film_in(dir: &Path) -> Result<(), End> {
    use rehearse::working;
    let began = Instant::now();
    let c = rehearse::copy_in(dir).map_err(End::Error)?;
    let (mut s, ctx) = (c.studio, c.ctx);
    let film = &c.state["film"];
    let ext = film["ext"].as_str().unwrap_or("mp4");
    let took: Vec<f64> = film["took"].as_array().map(|a| a.iter().map(|t| t.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default();
    let pixels = (film["pixels"].as_f64().unwrap_or(1.0) as f32).clamp(1.0, 3.0);
    ctx.set_theme(if film["dark"] == true { egui::Theme::Dark } else { egui::Theme::Light });
    let mut screen = screen::Screen::new(&ctx, c.screen, pixels).map_err(End::Window)?;
    // The stitches as the window draws them, where the GPU can.
    s.renderer = crate::gpu::Renderer::Wgpu;
    if let Ok(g) = crate::gpu::StitchGpu::new_wgpu(screen.state()) {
        s.gpu = Some(std::cell::RefCell::new(g));
    }
    // The window laid out and the design planned, as the person has them.
    let mut frames = 0;
    loop {
        let busy = working(&s);
        if busy {
            s.hurry_plan();
        }
        screen.frame(&mut s);
        frames += 1;
        if (frames >= 8 && !working(&s)) || began.elapsed() > Duration::from_secs(20) {
            break;
        }
        if busy {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    if let Some(v) = c.view {
        s.ws.view = v;
        s.fit_pending = false;
        screen.frame(&mut s);
        screen.frame(&mut s);
    }
    // The lesson, waiting at its start; then its video, as the window
    // would make it, but for where the frames come from.
    let steps = c.lesson.steps.clone();
    s.teach.start_paused = true;
    s.teach.asked_anew = true;
    s.teach.ctx = Some(ctx.clone());
    s.teach_start(c.lesson);
    if let Some(run) = &mut s.teach.open {
        run.took = took.clone();
    }
    s.teach_film_here(dir.join("video").with_extension(ext));
    if s.teach.film.is_none() {
        return Err(End::Error("the lesson couldn't be started".into()));
    }
    let mut told = Instant::now() - Duration::from_secs(1);
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    loop {
        let busy = working(&s);
        if busy {
            s.hurry_plan();
        }
        let at = Instant::now();
        let out = screen.frame(&mut s);
        if let Some(f) = &mut s.teach.film
            && let Some((when, part)) = f.rec.wanted()
        {
            let image = screen.picture(out).map_err(End::Error)?;
            f.rec.give(image, when, ctx.pixels_per_point(), part);
        }
        if let Some(what) = rehearse::stopped() {
            return Err(End::Window(format!("the lesson comes to {what}")));
        }
        if s.file_dialog_open() {
            return Err(End::Window("the lesson comes to the system's file dialog".into()));
        }
        if began.elapsed() > LIMIT {
            return Err(End::Error("it took too long to make".into()));
        }
        // (The app that asked for it has gone, without stopping this
        // copy: there's no one to make it for.)
        #[cfg(unix)]
        if std::os::unix::process::parent_id() != parent {
            return Err(End::Error("the app that asked for it has quit".into()));
        }
        if told.elapsed() > Duration::from_millis(200) {
            told = Instant::now();
            let (done, k, n) = progress(&s, &steps, &took);
            put(dir, PROGRESS, &serde_json::json!({ "done": done, "at": k, "of": n }));
        }
        if s.teach.film.is_none() {
            // Its file being finished: wait for the encoder without rendering
            // full UI frames every 15 ms.
            while let Some(saving) = &s.teach.film_saving {
                if let Some(done) = saving.poll() {
                    s.teach.film_saving = None;
                    s.teach.filmed = Some(match done {
                        Ok(_) => Filmed::Saved,
                        Err(e) => Filmed::Failed(e),
                    });
                    break;
                }
                if began.elapsed() > LIMIT {
                    return Err(End::Error("it took too long to make".into()));
                }
                #[cfg(unix)]
                if std::os::unix::process::parent_id() != parent {
                    return Err(End::Error("the app that asked for it has quit".into()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            break;
        }
        // (While the app is at work on something a step began, a frame
        // takes the time it stands for: see `rehearse::working`.)
        if busy {
            let due = Duration::from_secs_f64(screen::DT);
            if let Some(left) = due.checked_sub(at.elapsed()) {
                std::thread::sleep(left);
            }
        }
    }
    match s.teach.filmed.take() {
        Some(Filmed::Saved) => Ok(()),
        Some(Filmed::Step(why)) => Err(End::Step(why)),
        Some(Filmed::Failed(why)) => Err(End::Error(why)),
        None => Err(End::Error("no video was made".into())),
    }
}

/// How much of the video is made, of 1, and the step it's at of how many:
/// by how long each step took when it was shown (or is guessed to take).
#[cfg(feature = "wgpu")]
fn progress(s: &Studio, steps: &[Step], took: &[f64]) -> (f64, usize, usize) {
    let n = steps.len();
    let long = |k: usize| took.get(k).copied().filter(|t| *t > 0.0).unwrap_or_else(|| step_guess(&steps[k])) + 0.7;
    let Some(run) = &s.teach.open else { return (1.0, n, n) };
    let at = run.at.min(n);
    let stage = s.teach.film.as_ref().map(|f| f.stage);
    let done = match stage {
        Some(Stage::Lead(_) | Stage::Title(_)) => 0.0,
        Some(Stage::Rolling) => {
            let all: f64 = (0..n).map(long).sum();
            let mut so_far: f64 = (0..at).map(long).sum();
            if at < n && matches!(run.state, State::Acting(_)) {
                so_far += (s.teach.clock - run.began).clamp(0.0, long(at) * 0.95);
            }
            0.02 + 0.93 * (so_far / all.max(0.1)).clamp(0.0, 1.0)
        }
        Some(Stage::Tail(_)) => 0.96,
        None => 0.99,
    };
    (done, (at + 1).min(n), n)
}

/// The copy's screen: frames of a ZigZag with no window, each a sixtieth
/// of a second on from the last by its own clock, and a picture of any of
/// them, drawn on the GPU as the window is.
#[cfg(feature = "wgpu")]
mod screen {
    use super::Studio;
    use eframe::egui;
    use eframe::egui_wgpu::{self, wgpu};
    use egui::{Pos2, Rect, Vec2};
    use std::time::Duration;

    pub const DT: f64 = 1.0 / 60.0;
    const WAIT: Duration = Duration::from_secs(10);

    pub struct Screen {
        ctx: egui::Context,
        rs: egui_wgpu::RenderState,
        size: Vec2,
        /// The display's pixels to a point, as the person's has.
        pixels: f32,
        time: f64,
        /// Textures the last frame was done with: let go of once any
        /// picture of it is taken.
        free: Vec<egui::TextureId>,
        /// What a picture is drawn into and read back from, and its size.
        target: Option<(wgpu::Texture, wgpu::Buffer, [u32; 2])>,
    }

    /// (wgpu's set-up is ready when asked, off the web: nothing to wait
    /// on but the call itself.)
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    impl Screen {
        /// Err: there's no GPU here to draw on without a window.
        pub fn new(ctx: &egui::Context, size: Vec2, pixels: f32) -> Result<Self, String> {
            let setup = egui_wgpu::WgpuSetup::without_display_handle();
            let instance = block_on(setup.new_instance());
            let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
            let options = egui_wgpu::RendererOptions { dithering: true, ..Default::default() };
            let rs = block_on(egui_wgpu::RenderState::create(&config, &instance, None, options))
                .map_err(|e| format!("no GPU to draw on out of sight ({e})"))?;
            if !matches!(rs.target_format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm) {
                return Err(format!("the GPU draws in {:?}", rs.target_format));
            }
            Ok(Screen { ctx: ctx.clone(), rs, size, pixels, time: 0.0, free: Vec::new(), target: None })
        }

        pub fn state(&self) -> &egui_wgpu::RenderState {
            &self.rs
        }

        /// The next frame of `s`: what it drew.
        pub fn frame(&mut self, s: &mut Studio) -> egui::FullOutput {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                predicted_dt: DT as f32,
                focused: true,
                ..Default::default()
            };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.pixels);
            let mut out = self.ctx.run_ui(input, |ui| s.frame(ui));
            let mut renderer = self.rs.renderer.write();
            for id in self.free.drain(..) {
                renderer.free_texture(&id);
            }
            for (id, deltas) in out.textures_delta.set.drain() {
                for delta in &deltas {
                    renderer.update_texture(&self.rs.device, &self.rs.queue, id, delta);
                }
            }
            self.free.extend(out.textures_delta.free.drain());
            self.time += DT;
            out
        }

        /// A picture of the frame that drew `out`.
        pub fn picture(&mut self, out: egui::FullOutput) -> Result<egui::ColorImage, String> {
            let (device, queue) = (&self.rs.device, &self.rs.queue);
            let ppp = self.ctx.pixels_per_point();
            let px = self.ctx.content_rect().size() * ppp;
            let size = [(px.x.round() as u32).max(1), (px.y.round() as u32).max(1)];
            let screen = egui_wgpu::ScreenDescriptor { pixels_per_point: ppp, size_in_pixels: size };
            // (A row of the buffer is as long as wgpu wants it: a
            // multiple of its alignment.)
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
            let row = size[0] as usize * 4;
            let padded = row.div_ceil(align) * align;
            if self.target.as_ref().is_none_or(|t| t.2 != size) {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lesson video frame"),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.rs.target_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("lesson video frame, read back"),
                    size: (padded * size[1] as usize) as u64,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.target = Some((texture, buffer, size));
            }
            let (texture, buffer, _) = self.target.as_ref().unwrap();
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let jobs = self.ctx.tessellate(out.shapes, ppp);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lesson video") });
            let user = {
                let mut renderer = self.rs.renderer.write();
                renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen)
            };
            {
                let renderer = self.rs.renderer.read();
                let mut pass = encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("lesson video"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                            depth_slice: None,
                        })],
                        ..Default::default()
                    })
                    .forget_lifetime();
                renderer.render(&mut pass, &jobs, &screen);
            }
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: None },
                },
                wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            );
            let index = queue.submit(user.into_iter().chain(std::iter::once(encoder.finish())));
            let slice = buffer.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| drop(tx.send(r)));
            device
                .poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(WAIT) })
                .map_err(|e| format!("the GPU didn't answer ({e})"))?;
            rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
            let swap = self.rs.target_format == wgpu::TextureFormat::Bgra8Unorm;
            let mut pixels = Vec::with_capacity(size[0] as usize * size[1] as usize);
            {
                let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
                for line in data.chunks_exact(padded) {
                    for p in line[..row].chunks_exact(4) {
                        // (Opaque: the window has nothing behind it.)
                        pixels.push(if swap {
                            egui::Color32::from_rgb(p[2], p[1], p[0])
                        } else {
                            egui::Color32::from_rgb(p[0], p[1], p[2])
                        });
                    }
                }
            }
            buffer.unmap();
            Ok(egui::ColorImage::new([size[0] as usize, size[1] as usize], pixels))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_time_left_is_said_no_finer_than_its_known() {
        assert_eq!(left_words(3.0), "A few seconds left");
        assert_eq!(left_words(9.0), "About 10 seconds left");
        assert_eq!(left_words(23.0), "About 25 seconds left");
        assert_eq!(left_words(70.0), "About a minute left");
        assert_eq!(left_words(200.0), "About 3 minutes left");
    }

    #[test]
    fn a_video_of_the_window_is_made_where_theres_no_copy_to_make_it() {
        // (A test has no app to start a copy of: as where none starts.)
        use egui_kittest::Harness;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(6);
        h.state_mut().egui_ctx = Some(h.ctx.clone());
        h.state_mut().teach.start_paused = true;
        let r = h.state_mut().run_tool("teach", &json!({ "steps": [{ "say": "The Select tool.", "do": [{ "tool": "Select" }] }] }));
        assert!(!r.is_error);
        let to = std::env::temp_dir().join(format!("zigzag-unseen-{}.gif", std::process::id()));
        h.state_mut().teach_film(to);
        assert!(h.state().teach.making.is_none() && h.state().teach.film.is_some());
        h.state_mut().teach_end();
    }

    /// The whole of it, with the app itself for the copy: the video is
    /// made with no window, the lesson's bar says how far along it is,
    /// and the file is put where it was asked for. Needs the app built
    /// beside the tests, from the same source (`cargo build --features
    /// gui --bin zigzag-studio`), so it's run by hand. `ZIGZAG_UNSEEN_TO`
    /// keeps the video there to look at.
    #[test]
    #[ignore]
    fn a_lessons_video_is_made_out_of_sight_and_the_bar_says_how_far_along() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/zigzag-studio");
        assert!(app.is_file(), "build the app first: {}", app.display());
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/badge.svg");
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(6);
        h.state_mut().egui_ctx = Some(h.ctx.clone());
        h.state_mut().teach.rehearse_with = Some(app);
        h.state_mut().teach.start_paused = true;
        let name = h.state().ed.names[0].clone();
        let lesson = json!({ "title": "A satin sun", "steps": [
            { "say": "Pick the sun with the Select tool.", "do": [{ "tool": "Select" }, { "click": { "object": name } }] },
            { "say": "Make it a satin, from the menus.", "do": [{ "menu": "Object > Stitch Type > Satin", "tip": "Every stitch type is here." }] },
        ] });
        let r = h.state_mut().run_tool("teach", &lesson);
        assert!(!r.is_error, "{:?}", r.content);
        let design = h.state().ed.doc.clone();
        let to = match std::env::var_os("ZIGZAG_UNSEEN_TO") {
            Some(p) => PathBuf::from(p),
            None => std::env::temp_dir().join(format!("zigzag-unseen-{}.mp4", std::process::id())),
        };
        let _ = std::fs::remove_file(&to);
        h.state_mut().teach_film(to.clone());
        assert!(h.state().teach.making.is_some(), "a copy was started");
        assert!(h.state().teach.film.is_none(), "and the window isn't recorded");
        let began = Instant::now();
        let (mut most, mut said) = (0.0f32, false);
        while h.state().teach.making.is_some() {
            assert!(began.elapsed() < Duration::from_secs(240), "it never finished");
            h.step();
            if let Some(m) = &h.state().teach.making {
                assert!(m.done >= most, "never back");
                most = m.done;
                said |= h.query_by_label("Making the video").is_some();
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let status = h.state().ws.status.clone();
        assert!(status.starts_with("Saved the lesson's video"), "{status}");
        assert!(said, "the bar said it was being made");
        assert!(most > 0.5, "and how far along it was: {most}");
        let (to, _) = crate::film::encoder_for(&to);
        let bytes = std::fs::read(&to).unwrap();
        assert!(bytes.len() > 20_000, "{} bytes", bytes.len());
        // The window was the person's throughout: the lesson where it
        // was, the design untouched.
        assert!(h.state().teach.is_open());
        assert_eq!(h.state().ed.doc.shapes.len(), design.shapes.len());
        if std::env::var_os("ZIGZAG_UNSEEN_TO").is_none() {
            let _ = std::fs::remove_file(&to);
        }
    }
}
