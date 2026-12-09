//! A lesson saved as a video: the window's frames, as the lesson is played
//! through again, written to a file as they come.
//!
//! The frames are egui's own screenshots of the window (so the system's
//! pointer isn't in them, only the teacher's), asked for at most
//! [`FPS`] times a second, each with the time it was taken. A worker
//! thread makes the file from them, so the lesson isn't slowed; if the
//! worker falls behind, a frame is left out and the one before stays on
//! screen longer.
//!
//! A frame needn't be the whole window: each is given with the part of
//! the window it shows (the lesson's camera, drawn in on what the teacher
//! is doing), and that part fills the video's frame. And the video's
//! clock stops while the lesson waits for the app, so the wait isn't in
//! the video.
//!
//! - **MP4** (H.264): on a Mac through the system's own encoder
//!   (AVFoundation's asset writer); elsewhere through `ffmpeg`, when it's
//!   installed (found on the `PATH`).
//! - **GIF**: everywhere, by the `gif` crate: at most 12 frames a second,
//!   and only the part of the window that changed in each.
//!
//! An MP4 can end on a short clip with sound (an [`Ending`]): the lesson's
//! last frame fades to the clip's ground, and the clip follows, as large as
//! fits in the video's frame. A video that ends so has a sound track, silent
//! until the clip. Where the clip can't be read, the lesson's video is
//! saved without it.

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;

/// At most this many frames a second.
pub const FPS: f64 = 30.0;
/// Frames waiting to be written before new ones are left out.
const QUEUE: usize = 6;

/// What makes the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Encoder {
    /// The Mac's own (AVFoundation): an MP4.
    #[cfg(target_os = "macos")]
    System,
    /// `ffmpeg`, at this path: an MP4. (Not on a Mac, which has its own.)
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Ffmpeg(PathBuf),
    Gif,
}

/// `ffmpeg`, if it's installed where programs are looked for.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// What makes an MP4 here, if anything does.
fn mp4() -> Option<Encoder> {
    #[cfg(target_os = "macos")]
    {
        Some(Encoder::System)
    }
    #[cfg(not(target_os = "macos"))]
    {
        ffmpeg().map(Encoder::Ffmpeg)
    }
}

/// The kinds of file a lesson can be saved as here: (extension, MP4 or
/// not), the first the one offered.
pub fn formats() -> Vec<&'static str> {
    if mp4().is_some() { vec!["mp4", "gif"] } else { vec!["gif"] }
}

/// What makes the file `path` names, and the path with the extension that
/// goes with it (a `.gif` is a GIF; anything else an MP4, where one can
/// be made, and a GIF where not).
pub fn encoder_for(path: &Path) -> (PathBuf, Encoder) {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "gif"
        && let Some(e) = mp4()
    {
        let path = if ext == "mp4" { path.to_path_buf() } else { path.with_extension("mp4") };
        return (path, e);
    }
    (path.with_extension("gif"), Encoder::Gif)
}

/// A short clip (an MP4: H.264 picture, AAC sound) that a video ends on.
#[derive(Clone, Copy)]
pub struct Ending {
    pub mp4: &'static [u8],
}

/// What's behind a clip's picture, to its own edges and past them: the
/// lesson fades to it before the clip (red, green, blue).
const GROUND: [u8; 3] = [6, 11, 23];
/// How many frames that fade takes: 0.3 s.
const FADE: u32 = 9;

/// A frame `k` of [`FADE`] steps of the way to the ground.
fn faded(rgba: &[u8], k: u32) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for p in out.chunks_exact_mut(4) {
        for (c, to) in p.iter_mut().zip(GROUND) {
            *c = ((*c as u32 * (FADE - k) + to as u32 * k + FADE / 2) / FADE) as u8;
        }
    }
    out
}

/// A clip's bytes in a file of their own, for what only reads files: gone
/// when it's dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(bytes: &[u8]) -> Option<Temp> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let name = format!("zigzag-ending-{}-{}.mp4", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst));
        let file = Temp(std::env::temp_dir().join(name));
        std::fs::write(&file.0, bytes).ok()?;
        Some(file)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Shot {
    image: Arc<egui::ColorImage>,
    at: Duration,
    /// The window's pixels to a point: a Retina window is halved.
    scale: f32,
    /// The part of the window the frame shows, in points (all of it, if
    /// none).
    part: Option<egui::Rect>,
}

/// What was written.
#[derive(Debug)]
pub struct Saved {
    /// How many frames of the window went into it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub frames: usize,
}

/// A recording under way.
pub struct Recorder {
    path: PathBuf,
    tx: Option<SyncSender<Shot>>,
    done: Receiver<Result<Saved, String>>,
    cancel: Arc<AtomicBool>,
    /// How long the recording was, microseconds: set when it's stopped.
    end: Arc<AtomicU64>,
    /// The video's clock, seconds: the window's, but for the waits left
    /// out. And the window's own, when it was last moved on.
    clock: f64,
    seen: Option<f64>,
    /// When the last frame was taken, by the video's clock.
    last: Option<f64>,
    /// There's no window to take frames of (a copy of ZigZag no one sees
    /// makes the video): each frame wanted is asked for with
    /// [`Recorder::wanted`] and handed over with [`Recorder::give`].
    unseen: bool,
    want: Option<(Duration, Option<egui::Rect>)>,
}

/// A recording that's stopped, its file still being finished.
pub struct Saving {
    pub path: PathBuf,
    done: Receiver<Result<Saved, String>>,
}

impl Saving {
    /// How it went, once it's known.
    pub fn poll(&self) -> Option<Result<Saved, String>> {
        match self.done.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("the encoder stopped".into())),
        }
    }

    /// Wait for it (tests).
    #[cfg(test)]
    pub fn wait(self) -> Result<Saved, String> {
        self.done.recv().unwrap_or_else(|_| Err("the encoder stopped".into()))
    }
}

impl Recorder {
    /// With no ending (tests).
    #[cfg(test)]
    pub fn start(path: PathBuf, encoder: Encoder, aspect: Option<f32>) -> Self {
        Self::start_with(path, encoder, aspect, None)
    }

    /// A recording that ends on a clip, if it's given one (an MP4 does; a
    /// GIF ends where the lesson does).
    pub fn start_with(path: PathBuf, encoder: Encoder, aspect: Option<f32>, ending: Option<Ending>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Shot>(QUEUE);
        let (told, done) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let end = Arc::new(AtomicU64::new(0));
        {
            let (path, cancel, end) = (path.clone(), cancel.clone(), end.clone());
            let _ = std::thread::Builder::new().name("lesson-video".into()).spawn(move || {
                // (Under a name of its own until it's whole: what's at
                // `path` is the video, or what was there before.)
                let part = unfinished(&path);
                let r = write(&part, &encoder, aspect, ending, rx, &cancel, &end)
                    .and_then(|saved| std::fs::rename(&part, &path).map(|()| saved).map_err(|e| e.to_string()));
                if r.is_err() {
                    let _ = std::fs::remove_file(&part);
                }
                let _ = told.send(r);
            });
        }
        Recorder {
            path,
            tx: Some(tx),
            done,
            cancel,
            end,
            clock: 0.0,
            seen: None,
            last: None,
            unseen: false,
            want: None,
        }
    }

    /// Why the encoder has stopped already, if it has (the file can't be
    /// made there, there's no encoder for it after all): the recording
    /// is over, and needn't be played to its end to be told so.
    pub fn failed(&mut self) -> Option<String> {
        self.tx.as_ref()?;
        match self.done.try_recv() {
            Ok(Err(e)) => Some(e),
            Ok(Ok(_)) | Err(mpsc::TryRecvError::Disconnected) => Some("the encoder stopped".into()),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    /// Without a window: see [`Recorder::wanted`].
    pub fn unseen(mut self) -> Self {
        self.unseen = true;
        self
    }

    /// The frame that's due, where there's no window to take it from:
    /// when in the video it is, and the part of the screen it shows.
    #[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
    pub fn wanted(&mut self) -> Option<(Duration, Option<egui::Rect>)> {
        self.want.take()
    }

    /// How long the video is so far, seconds.
    pub fn length(&self) -> f64 {
        self.clock
    }

    /// This frame of the window, if it's time for one: `part` of it, in
    /// points. Call it each frame while recording; `wait` while what's on
    /// screen is only being waited for, which the video leaves out.
    pub fn shot(&mut self, ctx: &egui::Context, part: Option<egui::Rect>, wait: bool) {
        ctx.request_repaint_after(Duration::from_secs_f64(1.0 / FPS));
        let now = ctx.input(|i| i.time);
        // (A moment the app spent frozen is cut short the same way.)
        let dt = (now - self.seen.replace(now).unwrap_or(now)).clamp(0.0, 0.25);
        if wait {
            return;
        }
        if self.last.is_some() {
            self.clock += dt;
        }
        if self.last.is_some_and(|t| self.clock - t < 0.9 / FPS) {
            return;
        }
        let Some(tx) = self.tx.clone() else { return };
        self.last = Some(self.clock);
        let at = Duration::from_secs_f64(self.clock);
        if self.unseen {
            self.want = Some((at, part));
            return;
        }
        // (A test has no window to take a picture of: a small grey one
        // stands for it.)
        #[cfg(test)]
        {
            let image = Arc::new(egui::ColorImage::filled([64, 64], egui::Color32::GRAY));
            let _ = (tx.try_send(Shot { image, at, scale: 1.0, part: None }), part);
        }
        #[cfg(not(test))]
        {
            let scale = ctx.pixels_per_point();
            ctx.request_screenshot(move |image| {
                // (Behind: this one is left out.)
                let _ = tx.try_send(Shot { image, at, scale, part });
            });
        }
    }

    /// A frame given outright: every one is kept, the encoder waited for.
    #[cfg_attr(not(feature = "wgpu"), allow(dead_code))]
    pub fn give(&mut self, image: egui::ColorImage, at: Duration, scale: f32, part: Option<egui::Rect>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Shot { image: Arc::new(image), at, scale, part });
        }
    }

    /// Stop: the file is finished off the UI thread.
    pub fn stop(mut self) -> Saving {
        let long = Duration::from_secs_f64(self.clock + 1.0 / FPS);
        self.stop_at(long)
    }

    fn stop_at(&mut self, long: Duration) -> Saving {
        self.end.store(long.as_micros() as u64, Ordering::SeqCst);
        self.tx = None;
        let (_, never) = mpsc::channel();
        Saving { path: self.path.clone(), done: std::mem::replace(&mut self.done, never) }
    }

    /// Stop, and keep nothing.
    pub fn cancel(mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.tx = None;
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // (Dropped without being stopped: nothing is kept.)
        if self.tx.is_some() {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// The name a video is written under until it's whole: beside where it's
/// wanted, of the same kind (an encoder tells the kind by the name's end).
fn unfinished(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.part{}", path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()))
}

/// Where frames go.
trait Sink {
    /// A frame, `w` × `h` RGBA, shown from `at`.
    fn frame(&mut self, rgba: &[u8], at: Duration) -> Result<(), String>;
    /// What the video ends on, where it was opened with an [`Ending`]:
    /// from `from`, where the lesson ends, its last frame (`last`) fades
    /// to the ground, and the clip follows. Gives when the video ends
    /// then: `from` still, where there's no clip or it couldn't be read
    /// (the video is whole without it).
    fn ending(&mut self, _last: &[u8], from: Duration) -> Result<Duration, String> {
        Ok(from)
    }
    /// The last frame is shown until `end`.
    fn finish(self: Box<Self>, end: Duration) -> Result<(), String>;
}

/// The worker: frames until the recording is stopped, then the file's end.
fn write(
    path: &Path,
    encoder: &Encoder,
    aspect: Option<f32>,
    ending: Option<Ending>,
    rx: Receiver<Shot>,
    cancel: &AtomicBool,
    end: &AtomicU64,
) -> Result<Saved, String> {
    let mut sink: Option<(Box<dyn Sink>, [f32; 4], usize, usize)> = None;
    let mut frames = 0;
    // The last frame, as it went into the video: what an ending fades from.
    let mut shown = Vec::new();
    let mut last = Duration::ZERO;
    for shot in rx {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let [w, h] = shot.image.size;
        if sink.is_none() {
            // A Retina window at half its pixels (a point to a pixel);
            // even sides, as H.264 wants.
            let by = if shot.scale >= 1.75 || w > 3840 { 2 } else { 1 };
            let (ow, oh, whole) = match aspect {
                None => {
                    let (ow, oh) = ((w / by) & !1, (h / by) & !1);
                    (ow, oh, [0.0, 0.0, (ow * by) as f32, (oh * by) as f32])
                }
                // A shape of its own: the size such a video is shared at
                // (a smaller one where the window hasn't the pixels for
                // it), and of the whole window its middle.
                Some(a) => {
                    let (ow, oh) = shaped(w, h, a);
                    let (fw, fh) = ((w as f32).min(h as f32 * a), (h as f32).min(w as f32 / a));
                    (ow, oh, [(w as f32 - fw) / 2.0, (h as f32 - fh) / 2.0, fw, fh])
                }
            };
            if ow < 16 || oh < 16 || w < 16 || h < 16 {
                return Err("the window is too small".into());
            }
            let _ = std::fs::remove_file(path);
            sink = Some((open(encoder, path, ow, oh, ending)?, whole, ow, oh));
        }
        let (s, whole, ow, oh) = sink.as_mut().unwrap();
        // (Times only go forward.)
        let at = if frames > 0 { shot.at.max(last + Duration::from_millis(1)) } else { Duration::ZERO };
        // The part of the window it shows, in the picture's own pixels
        // (all of it, as the window was at the first frame, if none).
        let part = match shot.part {
            Some(r) => [r.left() * shot.scale, r.top() * shot.scale, r.width() * shot.scale, r.height() * shot.scale],
            None => *whole,
        };
        let rgba = fit(&shot.image, part, *ow, *oh);
        s.frame(&rgba, at)?;
        if ending.is_some() {
            shown = rgba;
        }
        last = at;
        frames += 1;
    }
    if cancel.load(Ordering::SeqCst) {
        drop(sink);
        return Err("cancelled".into());
    }
    let Some((mut s, ..)) = sink else {
        return Err("no frame of the window was taken".into());
    };
    let mut long = Duration::from_micros(end.load(Ordering::SeqCst)).max(last + Duration::from_millis(33));
    if ending.is_some() {
        long = s.ending(&shown, long)?;
    }
    s.finish(long)?;
    Ok(Saved { frames })
}

/// The size of a video `aspect` wide for its height (not the window's own
/// shape), made of a window `w` × `h` pixels: 1080 across, as such videos
/// are shared, or 720 where the window has fewer than 800 pixels of its
/// own to give it; even sides.
fn shaped(w: usize, h: usize, aspect: f32) -> (usize, usize) {
    let has = (w as f32).min(h as f32 * aspect);
    let ow = if has >= 800.0 { 1080 } else { 720 };
    (ow, ((ow as f32 / aspect).round() as usize + 1) & !1)
}

fn open(
    encoder: &Encoder,
    path: &Path,
    w: usize,
    h: usize,
    ending: Option<Ending>,
) -> Result<Box<dyn Sink>, String> {
    Ok(match encoder {
        #[cfg(target_os = "macos")]
        Encoder::System => Box::new(system::Writer::open(path, w, h, ending)?),
        Encoder::Ffmpeg(program) => Box::new(Ffmpeg::open(program, path, w, h, ending)?),
        Encoder::Gif => Box::new(Gif::open(path, w, h)?),
    })
}

/// `part` of `image` (x, y, width, height, in its pixels) as `ow` × `oh`
/// opaque RGBA. Made smaller, each pixel is the mean of four of the
/// picture's (all four that it stands for, at half size); made larger, or
/// about the same, it's weighed from the four round it. What's past the
/// picture's edge (a window made smaller since) is its edge again.
fn fit(image: &egui::ColorImage, part: [f32; 4], ow: usize, oh: usize) -> Vec<u8> {
    let [w, h] = image.size;
    let px = &image.pixels;
    let mut out = vec![255u8; ow * oh * 4];
    if w == 0 || h == 0 {
        return out;
    }
    let [x0, y0, pw, ph] = part;
    let (fx, fy) = (pw / ow as f32, ph / oh as f32);
    // For each pixel across (and each down): the two of the picture's it's
    // made from, and how much of the second (of 256).
    let taps = |n: usize, from: f32, f: f32, most: usize| -> Vec<(usize, usize, u32)> {
        let at = |v: f32| (v.max(0.0) as usize).min(most - 1);
        (0..n)
            .map(|k| {
                if f > 1.25 {
                    // (Smaller: the two a quarter and three quarters of
                    // the way across what it stands for, evenly.)
                    (at(from + (k as f32 + 0.25) * f), at(from + (k as f32 + 0.75) * f), 128)
                } else {
                    let v = (from + (k as f32 + 0.5) * f - 0.5).clamp(0.0, (most - 1) as f32);
                    (at(v), at(v + 1.0), (v.fract() * 256.0) as u32)
                }
            })
            .collect()
    };
    let (xs, ys) = (taps(ow, x0, fx, w), taps(oh, y0, fy, h));
    for (y, &(ya, yb, wy)) in ys.iter().enumerate() {
        let (ra, rb) = (&px[ya * w..(ya + 1) * w], &px[yb * w..(yb + 1) * w]);
        let row = &mut out[y * ow * 4..(y + 1) * ow * 4];
        for (o, &(xa, xb, wx)) in row.chunks_exact_mut(4).zip(&xs) {
            let (p, q, r, t) = (ra[xa].to_array(), ra[xb].to_array(), rb[xa].to_array(), rb[xb].to_array());
            for k in 0..3 {
                let top = p[k] as u32 * (256 - wx) + q[k] as u32 * wx;
                let low = r[k] as u32 * (256 - wx) + t[k] as u32 * wx;
                o[k] = ((top * (256 - wy) + low * wy + (1 << 15)) >> 16) as u8;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------
// ffmpeg

/// Raw frames down `ffmpeg`'s standard input, at a steady [`FPS`]: a frame
/// is written again for as long as it stayed on screen.
///
/// A clip the video ends on is read by a second `ffmpeg`, as frames of
/// the video's own size, and its sound is put in by a third once the
/// picture's file is finished.
struct Ffmpeg {
    child: std::process::Child,
    /// What it says of its errors, read as it's said (a pipe left
    /// unread fills, and ffmpeg would wait on it for ever).
    said: Option<std::thread::JoinHandle<String>>,
    /// The frame not yet written out, and the count of frames before it.
    held: Option<(Vec<u8>, i64)>,
    program: PathBuf,
    path: PathBuf,
    w: usize,
    h: usize,
    ending: Option<Ending>,
    /// The clip whose sound is still to be put in, once its picture is:
    /// when in the video it starts, and when the video ends (seconds).
    sound: Option<(Temp, f64, f64)>,
}

impl Ffmpeg {
    fn open(program: &Path, path: &Path, w: usize, h: usize, ending: Option<Ending>) -> Result<Self, String> {
        use std::process::{Command, Stdio};
        let mut c = Command::new(program);
        c.args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"])
            .args(["-s", &format!("{w}x{h}"), "-r", &format!("{FPS}"), "-i", "-", "-an"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"])
            .args(["-movflags", "+faststart"])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = crate::no_console(&mut c).spawn().map_err(|e| format!("ffmpeg: {e}"))?;
        let said = child.stderr.take().and_then(|mut e| {
            std::thread::Builder::new()
                .name("lesson-video-errors".into())
                .spawn(move || {
                    use std::io::Read;
                    let mut said = String::new();
                    let _ = e.read_to_string(&mut said);
                    said
                })
                .ok()
        });
        let (program, path) = (program.to_path_buf(), path.to_path_buf());
        Ok(Ffmpeg { child, said, held: None, program, path, w, h, ending, sound: None })
    }

    /// The clip's frames, each as the video's own (`ffmpeg` fits it in the
    /// middle, the ground round it), after the lesson's last frame out to
    /// its end (`end` seconds) and the fade from it: the frame of the
    /// video the clip starts at, and how many frames of it there were.
    /// None, and nothing written, if it gave no frame.
    fn clip(&mut self, from: &mut impl std::io::Read, last: &[u8], end: f64) -> Result<Option<(i64, i64)>, String> {
        let mut frame = vec![0u8; self.w * self.h * 4];
        let (mut start, mut n) = (0, 0);
        while from.read_exact(&mut frame).is_ok() {
            if n == 0 {
                let Some((was, k)) = self.held.take() else { return Ok(None) };
                let end = ((end * FPS).round() as i64).max(k + 1);
                self.put(&was, end - k)?;
                for k in 1..=FADE {
                    self.put(&faded(last, k), 1)?;
                }
                start = end + FADE as i64;
            }
            self.put(&frame, 1)?;
            n += 1;
        }
        Ok((n > 0).then_some((start, n)))
    }

    /// The clip's sound put into the finished file, from `at` seconds
    /// (silence before it) to the video's end at `long`: the picture as it
    /// is, in a copy that takes the file's place. Where that can't be done
    /// the file stays as it was, silent.
    fn sound(&self, clip: &Path, at: f64, long: f64) {
        use std::process::{Command, Stdio};
        let part = self.path.with_extension("sound.mp4");
        let ms = (at * 1000.0).round() as i64;
        let mut c = Command::new(&self.program);
        c.args(["-y", "-loglevel", "error", "-i"])
            .arg(&self.path)
            .arg("-i")
            .arg(clip)
            .args(["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy"])
            .args(["-af", &format!("aformat=sample_rates=48000:channel_layouts=stereo,adelay={ms}|{ms}")])
            .args(["-c:a", "aac", "-b:a", "128k", "-t", &format!("{long:.3}")])
            .args(["-movflags", "+faststart"])
            .arg(&part)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let made = crate::no_console(&mut c).status().is_ok_and(|s| s.success());
        if !made || std::fs::rename(&part, &self.path).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    fn put(&mut self, rgba: &[u8], times: i64) -> Result<(), String> {
        use std::io::Write;
        let Some(to) = self.child.stdin.as_mut() else { return Err(self.why()) };
        for _ in 0..times {
            if to.write_all(rgba).is_err() {
                return Err(self.why());
            }
        }
        Ok(())
    }

    /// What ffmpeg said of why it stopped.
    fn why(&mut self) -> String {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
        let said = self.said.take().and_then(|t| t.join().ok()).unwrap_or_default();
        let said = said.trim();
        if said.is_empty() { "ffmpeg stopped".into() } else { format!("ffmpeg: {said}") }
    }
}

impl Sink for Ffmpeg {
    fn frame(&mut self, rgba: &[u8], at: Duration) -> Result<(), String> {
        let mut n = (at.as_secs_f64() * FPS).round() as i64;
        if let Some((was, k)) = self.held.take() {
            n = n.max(k + 1);
            self.put(&was, n - k)?;
        }
        self.held = Some((rgba.to_vec(), n));
        Ok(())
    }

    fn ending(&mut self, last: &[u8], from: Duration) -> Result<Duration, String> {
        use std::process::{Command, Stdio};
        let Some(clip) = self.ending.take().and_then(|e| Temp::new(e.mp4)) else { return Ok(from) };
        let (w, h, [r, g, b]) = (self.w, self.h, GROUND);
        let fitted = format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease,format=rgba,\
             pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=0x{r:02x}{g:02x}{b:02x},fps={FPS}"
        );
        let mut c = Command::new(&self.program);
        c.args(["-loglevel", "error", "-i"])
            .arg(&clip.0)
            .args(["-an", "-vf", &fitted, "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut reader) = crate::no_console(&mut c).spawn() else { return Ok(from) };
        let frames = match reader.stdout.take() {
            Some(mut out) => self.clip(&mut out, last, from.as_secs_f64()),
            None => Ok(None),
        };
        let _ = reader.kill();
        let _ = reader.wait();
        let Some((start, n)) = frames? else { return Ok(from) };
        let (at, long) = (start as f64 / FPS, (start + n) as f64 / FPS);
        self.sound = Some((clip, at, long));
        Ok(Duration::from_secs_f64(long))
    }

    fn finish(mut self: Box<Self>, end: Duration) -> Result<(), String> {
        if let Some((was, k)) = self.held.take() {
            let n = ((end.as_secs_f64() * FPS).round() as i64).max(k + 1);
            self.put(&was, n - k)?;
        }
        drop(self.child.stdin.take());
        match self.child.wait() {
            Ok(s) if s.success() => {
                if let Some((clip, at, long)) = self.sound.take() {
                    self.sound(&clip.0, at, long);
                }
                Ok(())
            }
            _ => Err(self.why()),
        }
    }
}

impl Drop for Ffmpeg {
    fn drop(&mut self) {
        // (Left unfinished: stopped, not waited out.)
        if self.child.stdin.is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

// ---------------------------------------------------------------------
// GIF

/// At most this often, a GIF's frames (hundredths of a second).
const GIF_EVERY: u64 = 8;

/// A GIF: each frame only the part of the window that changed since the
/// last, with colours of its own, kept on screen until the next change.
struct Gif {
    to: gif::Encoder<std::io::BufWriter<std::fs::File>>,
    w: usize,
    h: usize,
    /// A pixel for each `by` × `by` of the frames given.
    by: usize,
    /// The window as the frames so far leave it.
    shown: Vec<u8>,
    /// The frame not yet written (how long it's shown isn't known until
    /// the next), and when it's from.
    held: Option<(gif::Frame<'static>, Duration)>,
}

impl Gif {
    fn open(path: &Path, w: usize, h: usize) -> Result<Self, String> {
        // (Half again past a thousand pixels: a GIF of a whole window is
        // large as it is.)
        let by = if w > 1000 { 2 } else { 1 };
        let (gw, gh) = (w / by, h / by);
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut to = gif::Encoder::new(std::io::BufWriter::new(file), gw as u16, gh as u16, &[])
            .map_err(|e| e.to_string())?;
        to.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        Ok(Gif { to, w, h, by, shown: Vec::new(), held: None })
    }

    fn put(&mut self, until: Duration) -> Result<(), String> {
        if let Some((mut f, at)) = self.held.take() {
            let shown = until.saturating_sub(at).as_millis() as u64 / 10;
            f.delay = shown.clamp(2, u16::MAX as u64) as u16;
            self.to.write_frame(&f).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl Sink for Gif {
    fn frame(&mut self, rgba: &[u8], at: Duration) -> Result<(), String> {
        if self.held.as_ref().is_some_and(|(_, t)| (at.saturating_sub(*t).as_millis() as u64) < GIF_EVERY * 10) {
            return Ok(());
        }
        let (gw, gh) = (self.w / self.by, self.h / self.by);
        let small: Vec<u8> = if self.by == 1 {
            rgba.to_vec()
        } else {
            let mut out = vec![255u8; gw * gh * 4];
            for y in 0..gh {
                for x in 0..gw {
                    for k in 0..3 {
                        let at = |dx: usize, dy: usize| rgba[((2 * y + dy) * self.w + 2 * x + dx) * 4 + k] as u32;
                        out[(y * gw + x) * 4 + k] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8;
                    }
                }
            }
            out
        };
        // The part that changed (all of it, the first time).
        let (mut x0, mut y0, mut x1, mut y1) = (gw, gh, 0, 0);
        if self.shown.is_empty() {
            (x0, y0, x1, y1) = (0, 0, gw, gh);
        } else {
            for y in 0..gh {
                let (a, b) = (&small[y * gw * 4..(y + 1) * gw * 4], &self.shown[y * gw * 4..(y + 1) * gw * 4]);
                if a == b {
                    continue;
                }
                let first = a.chunks_exact(4).zip(b.chunks_exact(4)).position(|(p, q)| p != q).unwrap_or(0);
                let last = a.chunks_exact(4).zip(b.chunks_exact(4)).rposition(|(p, q)| p != q).unwrap_or(gw - 1);
                (x0, x1) = (x0.min(first), x1.max(last + 1));
                (y0, y1) = (y0.min(y), y1.max(y + 1));
            }
        }
        if x1 <= x0 || y1 <= y0 {
            return Ok(()); // Nothing moved: the frame before stays.
        }
        let (bw, bh) = (x1 - x0, y1 - y0);
        let mut part = Vec::with_capacity(bw * bh * 4);
        for y in y0..y1 {
            part.extend_from_slice(&small[(y * gw + x0) * 4..(y * gw + x1) * 4]);
        }
        let mut f = gif::Frame::from_rgba_speed(bw as u16, bh as u16, &mut part, 10);
        f.left = x0 as u16;
        f.top = y0 as u16;
        f.dispose = gif::DisposalMethod::Keep;
        self.put(at)?;
        self.held = Some((f, at));
        self.shown = small;
        Ok(())
    }

    fn finish(mut self: Box<Self>, end: Duration) -> Result<(), String> {
        use std::io::Write;
        self.put(end)?;
        self.to.get_mut().flush().map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------
// The Mac's own encoder

#[cfg(target_os = "macos")]
mod system {
    use super::{Ending, FADE, FPS, GROUND, Sink, Temp, faded, fit};
    use eframe::egui;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_av_foundation::{
        AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetWriter, AVAssetWriterInput,
        AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus, AVFileTypeMPEG4, AVMediaTypeAudio,
        AVMediaTypeVideo, AVURLAsset, AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264,
        AVVideoCompressionPropertiesKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey, AVVideoWidthKey,
    };
    use objc2_core_foundation::CFRetained;
    use objc2_core_media::{
        CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, kCMBlockBufferAssureMemoryNowFlag,
        kCMTimeInvalid,
    };
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
        CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
    use std::path::Path;
    use std::ptr::NonNull;
    use std::time::{Duration, Instant};

    // The names sound's settings go by (AVFoundation's AVAudioSettings.h).
    #[allow(non_upper_case_globals)]
    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {
        static AVFormatIDKey: &'static NSString;
        static AVSampleRateKey: &'static NSString;
        static AVNumberOfChannelsKey: &'static NSString;
        static AVEncoderBitRateKey: &'static NSString;
        static AVLinearPCMBitDepthKey: &'static NSString;
        static AVLinearPCMIsBigEndianKey: &'static NSString;
        static AVLinearPCMIsFloatKey: &'static NSString;
        static AVLinearPCMIsNonInterleaved: &'static NSString;
    }

    /// Times are in milliseconds.
    const SCALE: i32 = 1000;
    /// Sound is 48,000 samples a second, each a pair (left, right) of
    /// 16-bit numbers: four bytes.
    const RATE: i64 = 48_000;
    const PAIR: usize = 4;
    /// Core Audio's names for sound as plain numbers, and as AAC.
    const PCM: u32 = u32::from_be_bytes(*b"lpcm");
    const AAC: u32 = u32::from_be_bytes(*b"aac ");

    pub struct Writer {
        writer: Retained<AVAssetWriter>,
        input: Retained<AVAssetWriterInput>,
        adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
        w: usize,
        h: usize,
        finished: bool,
        /// The clip it ends on, and the sound track it has for it.
        clip: Option<Clip>,
        sound: Option<Sound>,
    }

    /// A video's sound: silence while the lesson is shown (a track that
    /// starts with the picture plays everywhere; one that starts late
    /// needn't), then the clip's.
    struct Sound {
        input: Retained<AVAssetWriterInput>,
        /// What the clip's sound is, as it was read, and all of it.
        format: CFRetained<CMFormatDescription>,
        clip: Vec<u8>,
        /// How much is written so far, and where the clip's starts, once
        /// that's known: in samples.
        done: i64,
        from: Option<i64>,
        /// No more could be written: the track ends where it had got to
        /// (the picture is whole without it).
        over: bool,
    }

    /// The clip a video ends on, its picture ready to be read.
    struct Clip {
        reader: Retained<AVAssetReader>,
        picture: Retained<AVAssetReaderTrackOutput>,
        _file: Temp,
    }

    type Settings = NSDictionary<NSString, AnyObject>;

    impl Clip {
        /// The clip, and its sound if it has one that can be read.
        fn open(ending: Ending) -> Option<(Clip, Option<(CFRetained<CMFormatDescription>, Vec<u8>)>)> {
            let file = Temp::new(ending.mp4)?;
            let url = NSURL::from_file_path(&file.0)?;
            // SAFETY: AVFoundation's objects, made and used on this thread
            // alone; the settings are of the kind a track's output
            // documents (a pixel format by Core Video's own name for it,
            // which is an `NSString` as much as a `CFString`).
            unsafe {
                let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
                #[allow(deprecated)]
                let track = asset.tracksWithMediaType(AVMediaTypeVideo?).firstObject()?;
                let reader = AVAssetReader::assetReaderWithAsset_error(&asset).ok()?;
                let key = &*std::ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast::<NSString>();
                let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
                let settings = Settings::from_slices(&[key], &[bgra.as_ref()]);
                let picture =
                    AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
                picture.setAlwaysCopiesSampleData(false);
                if !reader.canAddOutput(&picture) {
                    return None;
                }
                reader.addOutput(&picture);
                let sound = Self::sound(&asset);
                Some((Clip { reader, picture, _file: file }, sound))
            }
        }

        /// All of the clip's sound, as [`RATE`] pairs a second, from the
        /// clip's start; and what describes it so to a writer.
        ///
        /// # Safety
        /// On the thread the asset was made on.
        unsafe fn sound(asset: &AVURLAsset) -> Option<(CFRetained<CMFormatDescription>, Vec<u8>)> {
            // SAFETY: as in `open`; a buffer's bytes are copied into room
            // made for exactly as many.
            unsafe {
                #[allow(deprecated)]
                let track = asset.tracksWithMediaType(AVMediaTypeAudio?).firstObject()?;
                let reader = AVAssetReader::assetReaderWithAsset_error(asset).ok()?;
                let (pcm, rate) = (NSNumber::new_u32(PCM), NSNumber::new_f64(RATE as f64));
                let (two, bits, no) = (NSNumber::new_i32(2), NSNumber::new_i32(16), NSNumber::new_bool(false));
                let settings = Settings::from_slices(
                    &[
                        AVFormatIDKey,
                        AVSampleRateKey,
                        AVNumberOfChannelsKey,
                        AVLinearPCMBitDepthKey,
                        AVLinearPCMIsFloatKey,
                        AVLinearPCMIsBigEndianKey,
                        AVLinearPCMIsNonInterleaved,
                    ],
                    &[
                        pcm.as_ref(),
                        rate.as_ref(),
                        two.as_ref(),
                        bits.as_ref(),
                        no.as_ref(),
                        no.as_ref(),
                        no.as_ref(),
                    ],
                );
                let output =
                    AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
                if !reader.canAddOutput(&output) {
                    return None;
                }
                reader.addOutput(&output);
                if !reader.startReading() {
                    return None;
                }
                let (mut format, mut bytes) = (None, Vec::new());
                while let Some(s) = output.copyNextSampleBuffer() {
                    let (n, Some(data)) = (s.num_samples() as usize, s.data_buffer()) else { continue };
                    let (len, long) = (data.data_length(), s.duration().seconds());
                    // (Not what was asked for: no sound, rather than noise.)
                    if n == 0 || len != n * PAIR || (long * RATE as f64 - n as f64).abs() > 1.0 {
                        return None;
                    }
                    if format.is_none() {
                        format = s.format_description();
                        // (Sound that starts after the picture: silence
                        // until it does.)
                        let late = s.presentation_time_stamp().seconds();
                        if late.is_finite() && late > 0.0 {
                            bytes.resize(((late * RATE as f64).round() as usize).min(RATE as usize * 60) * PAIR, 0);
                        }
                    }
                    let at = bytes.len();
                    bytes.resize(at + len, 0);
                    if data.copy_data_bytes(0, len, NonNull::new(bytes[at..].as_mut_ptr().cast())?) != 0 {
                        return None;
                    }
                }
                if reader.status() != AVAssetReaderStatus::Completed {
                    return None;
                }
                Some((format?, bytes))
            }
        }
    }

    fn time(at: Duration) -> CMTime {
        // SAFETY: a plain value made from two numbers.
        unsafe { CMTime::new(at.as_millis() as i64, SCALE) }
    }

    /// The sample a time is at.
    fn sample(at: Duration) -> i64 {
        at.as_millis() as i64 * (RATE / SCALE as i64)
    }

    /// Where a clip `cw` × `ch` goes in a video `w` × `h`: as large as
    /// fits, its shape kept, in the middle (x, y, width, height).
    pub(super) fn placed(cw: usize, ch: usize, w: usize, h: usize) -> [usize; 4] {
        let by = (w as f64 / cw as f64).min(h as f64 / ch as f64);
        let pw = ((cw as f64 * by).round() as usize).clamp(1, w);
        let ph = ((ch as f64 * by).round() as usize).clamp(1, h);
        [(w - pw) / 2, (h - ph) / 2, pw, ph]
    }

    /// `n` samples of sound for a writer, the first of them sample `at` of
    /// the video: `bytes` ([`PAIR`] to a sample), or silence if none.
    fn sound(format: &CMFormatDescription, bytes: Option<&[u8]>, n: usize, at: i64) -> Option<CFRetained<CMSampleBuffer>> {
        let len = n * PAIR;
        // SAFETY: the block is made here with memory of its own for `len`
        // bytes, and filled with no more than that (`bytes`, when given,
        // is `len` long); the sample buffer is given one timing and one
        // size, which Core Media copies, as it documents for sound of
        // samples all the same size.
        unsafe {
            let mut block: *mut CMBlockBuffer = std::ptr::null_mut();
            let r = CMBlockBuffer::create_with_memory_block(
                None,
                std::ptr::null_mut(),
                len,
                None,
                std::ptr::null(),
                0,
                len,
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            );
            let block = CFRetained::from_raw(NonNull::new(block).filter(|_| r == 0)?);
            let r = match bytes.filter(|b| b.len() == len) {
                Some(b) => CMBlockBuffer::replace_data_bytes(NonNull::from(b).cast(), &block, 0, len),
                None => CMBlockBuffer::fill_data_bytes(0, &block, 0, len),
            };
            if r != 0 {
                return None;
            }
            let timing = CMSampleTimingInfo {
                duration: CMTime::new(1, RATE as i32),
                presentationTimeStamp: CMTime::new(at, RATE as i32),
                decodeTimeStamp: kCMTimeInvalid,
            };
            let mut made: *mut CMSampleBuffer = std::ptr::null_mut();
            let r = CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(format),
                n as isize,
                1,
                &timing,
                1,
                &PAIR,
                NonNull::from(&mut made),
            );
            Some(CFRetained::from_raw(NonNull::new(made).filter(|_| r == 0)?))
        }
    }

    const MISSING: &str = "this macOS has no video writer";

    impl Writer {
        pub fn open(path: &Path, w: usize, h: usize, ending: Option<Ending>) -> Result<Self, String> {
            let url = NSURL::from_file_path(path).ok_or("the path can't be written to")?;
            let (clip, sound) = ending.and_then(Clip::open).map_or((None, None), |(c, s)| (Some(c), s));
            // SAFETY: AVFoundation's constants, read as the framework
            // gives them; the writer and its inputs are made and used on
            // this thread alone, with settings of the kinds it documents
            // (a codec name, numbers).
            unsafe {
                let key = |k: Option<&'static NSString>| k.ok_or(MISSING.to_string());
                let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, key(AVFileTypeMPEG4)?)
                    .map_err(|e| e.localizedDescription().to_string())?;
                // (Screens of flat colour and sharp text: about 4 bits a
                // pixel a second keeps the text clean.)
                let rate = NSNumber::new_i64(((w * h * 4) as i64).clamp(2_000_000, 20_000_000));
                let keys = NSNumber::new_i32(90);
                let compression = Settings::from_slices(
                    &[key(AVVideoAverageBitRateKey)?, key(AVVideoMaxKeyFrameIntervalKey)?],
                    &[rate.as_ref(), keys.as_ref()],
                );
                let (nw, nh) = (NSNumber::new_i64(w as i64), NSNumber::new_i64(h as i64));
                let settings = Settings::from_slices(
                    &[
                        key(AVVideoCodecKey)?,
                        key(AVVideoWidthKey)?,
                        key(AVVideoHeightKey)?,
                        key(AVVideoCompressionPropertiesKey)?,
                    ],
                    &[key(AVVideoCodecTypeH264)?.as_ref(), nw.as_ref(), nh.as_ref(), compression.as_ref()],
                );
                let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    key(AVMediaTypeVideo)?,
                    Some(&settings),
                );
                input.setExpectsMediaDataInRealTime(false);
                let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&input, None);
                if !writer.canAddInput(&input) {
                    return Err("the video writer can't take frames of this size".into());
                }
                writer.addInput(&input);
                // A track for the clip's sound, as AAC (a track there's no
                // adding once writing has started).
                let sound = sound.zip(AVMediaTypeAudio).and_then(|((format, clip), kind)| {
                    let (aac, rate) = (NSNumber::new_u32(AAC), NSNumber::new_f64(RATE as f64));
                    let (two, bits) = (NSNumber::new_i32(2), NSNumber::new_i32(128_000));
                    let settings = Settings::from_slices(
                        &[AVFormatIDKey, AVSampleRateKey, AVNumberOfChannelsKey, AVEncoderBitRateKey],
                        &[aac.as_ref(), rate.as_ref(), two.as_ref(), bits.as_ref()],
                    );
                    let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(kind, Some(&settings));
                    // (Sound given "as it comes" isn't waited for: the
                    // picture is taken whether or not the sound has
                    // caught up with it. Given the other way, the writer
                    // takes no more picture until it has sound for up to
                    // a second past it, which while the lesson is shown
                    // isn't known yet.)
                    input.setExpectsMediaDataInRealTime(true);
                    if !writer.canAddInput(&input) {
                        return None;
                    }
                    writer.addInput(&input);
                    Some(Sound { input, format, clip, done: 0, from: None, over: false })
                });
                let w_ = Writer { writer, input, adaptor, w, h, finished: false, clip, sound };
                if !w_.writer.startWriting() {
                    return Err(w_.why());
                }
                w_.writer.startSessionAtSourceTime(time(Duration::ZERO));
                Ok(w_)
            }
        }

        fn why(&self) -> String {
            // SAFETY: read on the thread the writer is used on.
            unsafe { self.writer.error() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "the video couldn't be written".into())
        }

        /// Whether the encoder has room for more sound: waited for, as
        /// it takes it when it has.
        fn room(&self, input: &AVAssetWriterInput) -> bool {
            let asked = Instant::now();
            // SAFETY: asked on the thread the writer is used on.
            unsafe {
                while !input.isReadyForMoreMediaData() {
                    if self.writer.status() != AVAssetWriterStatus::Writing || asked.elapsed() > Duration::from_secs(10)
                    {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            true
        }

        /// The sound up to `until`, where the video has any: silence, and
        /// from where the clip starts, the clip's (and silence again past
        /// its end).
        fn sound(&mut self, until: Duration) {
            let until = sample(until);
            while let Some(s) = self.sound.as_ref().filter(|s| s.done < until && !s.over) {
                // (Half a second at a time, at most.)
                let mut n = (until - s.done).min(RATE / 2) as usize;
                let mut bytes = None;
                if let Some(from) = s.from {
                    let at = (s.done - from).max(0) as usize * PAIR;
                    if s.done < from {
                        n = n.min((from - s.done) as usize);
                    } else if at < s.clip.len() {
                        n = n.min((s.clip.len() - at) / PAIR);
                        bytes = Some(&s.clip[at..at + n * PAIR]);
                    }
                }
                // SAFETY: sound of the kind the input was made for, on the
                // writer's thread, between its session's start and end.
                let put = sound(&s.format, bytes, n, s.done)
                    .is_some_and(|b| self.room(&s.input) && unsafe { s.input.appendSampleBuffer(&b) });
                if let Some(s) = self.sound.as_mut() {
                    s.done += n as i64;
                    s.over = !put;
                }
            }
        }

        /// A frame of the clip as one of the video's own: as large as fits
        /// in the middle, the ground round it. And when in the clip it's
        /// shown, and for how long.
        fn picture(&self, s: &CMSampleBuffer) -> Option<(Vec<u8>, Duration, Duration)> {
            // SAFETY: the buffer is read only between its lock and unlock,
            // a row at a time within the row length it reports, as the
            // four bytes to a pixel it was asked for in.
            let (image, at, long) = unsafe {
                let buffer = s.image_buffer()?;
                if CVPixelBufferGetPixelFormatType(&buffer) != kCVPixelFormatType_32BGRA
                    || CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) != 0
                {
                    return None;
                }
                let (cw, ch) = (CVPixelBufferGetWidth(&buffer), CVPixelBufferGetHeight(&buffer));
                let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
                let stride = CVPixelBufferGetBytesPerRow(&buffer);
                let mut pixels = Vec::new();
                if !base.is_null() && cw > 0 && ch > 0 && stride >= cw * 4 {
                    pixels.reserve_exact(cw * ch);
                    for y in 0..ch {
                        let row = std::slice::from_raw_parts(base.add(y * stride), cw * 4);
                        pixels.extend(row.chunks_exact(4).map(|p| egui::Color32::from_rgb(p[2], p[1], p[0])));
                    }
                }
                CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
                if pixels.is_empty() {
                    return None;
                }
                let image = egui::ColorImage::new([cw, ch], pixels);
                (image, s.presentation_time_stamp().seconds(), s.duration().seconds())
            };
            if !at.is_finite() || at < 0.0 {
                return None;
            }
            let long = if long.is_finite() && long > 0.0 { long } else { 1.0 / FPS };
            let [cw, ch] = image.size;
            let [x, y, pw, ph] = placed(cw, ch, self.w, self.h);
            let fitted = fit(&image, [0.0, 0.0, cw as f32, ch as f32], pw, ph);
            let mut out = [GROUND[0], GROUND[1], GROUND[2], 255].repeat(self.w * self.h);
            for (row, from) in fitted.chunks_exact(pw * 4).enumerate() {
                let to = ((y + row) * self.w + x) * 4;
                out[to..to + pw * 4].copy_from_slice(from);
            }
            Some((out, Duration::from_secs_f64(at), Duration::from_secs_f64(long)))
        }
    }

    impl Sink for Writer {
        fn frame(&mut self, rgba: &[u8], at: Duration) -> Result<(), String> {
            // SAFETY: the buffer is made here at the size asked for, and
            // written only between its lock and unlock, a row at a time
            // within the row length it reports.
            unsafe {
                let mut made: *mut CVPixelBuffer = std::ptr::null_mut();
                let r = CVPixelBufferCreate(
                    None,
                    self.w,
                    self.h,
                    kCVPixelFormatType_32BGRA,
                    None,
                    NonNull::from(&mut made),
                );
                let Some(made) = NonNull::new(made).filter(|_| r == 0) else {
                    return Err("out of memory for a video frame".into());
                };
                let buffer = CFRetained::from_raw(made);
                if CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::empty()) != 0 {
                    return Err("a video frame couldn't be written".into());
                }
                let base = CVPixelBufferGetBaseAddress(&buffer) as *mut u8;
                let stride = CVPixelBufferGetBytesPerRow(&buffer);
                if base.is_null() || stride < self.w * 4 {
                    CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::empty());
                    return Err("a video frame couldn't be written".into());
                }
                for y in 0..self.h {
                    let row = std::slice::from_raw_parts_mut(base.add(y * stride), self.w * 4);
                    let from = &rgba[y * self.w * 4..(y + 1) * self.w * 4];
                    for (o, c) in row.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                        o.copy_from_slice(&[c[2], c[1], c[0], 255]);
                    }
                }
                CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::empty());
                // The encoder takes frames as it has room for them. (Should
                // it be the sound a writer waits for, that isn't expected
                // to: silence is given ahead of the picture until it has
                // room, and a clip then starts no sooner than the silence
                // ends.)
                let asked = Instant::now();
                let mut ahead = at;
                while !self.input.isReadyForMoreMediaData() {
                    if self.writer.status() != AVAssetWriterStatus::Writing
                        || asked.elapsed() > Duration::from_secs(10)
                    {
                        return Err(self.why());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    if asked.elapsed() > Duration::from_millis(250) + (ahead - at) / 4 {
                        ahead += Duration::from_millis(100);
                        self.sound(ahead);
                    }
                }
                if !self.adaptor.appendPixelBuffer_withPresentationTime(&buffer, time(at)) {
                    return Err(self.why());
                }
            }
            // The sound keeps up with the picture.
            self.sound(at);
            Ok(())
        }

        fn ending(&mut self, last: &[u8], from: Duration) -> Result<Duration, String> {
            let Some(clip) = self.clip.take() else { return Ok(from) };
            // The clip's next frame (what the reading leaves behind let go
            // of frame by frame).
            let next = |w: &Writer| {
                autoreleasepool(|_| {
                    // SAFETY: on the thread the reader was made on, once
                    // it's reading.
                    unsafe { clip.picture.copyNextSampleBuffer() }.and_then(|s| w.picture(&s))
                })
            };
            // SAFETY: as above; started once.
            if !unsafe { clip.reader.startReading() } {
                return Ok(from);
            }
            // (Nothing of it can be read: no fade either.)
            let Some(mut frame) = next(self) else { return Ok(from) };
            let step = |k: u32| Duration::from_secs_f64(k as f64 / FPS);
            for k in 1..=FADE {
                self.frame(&faded(last, k), from + step(k - 1))?;
            }
            // The clip, its sound with its picture (the last of the fade
            // stays until then, should the silence already be past it).
            let mut start = from + step(FADE);
            if let Some(s) = self.sound.as_mut() {
                start = start.max(Duration::from_millis((s.done / (RATE / SCALE as i64)) as u64));
                s.from = Some(sample(start));
            }
            let mut shown = from + step(FADE - 1);
            loop {
                let (rgba, at, long) = frame;
                // (Times only go forward.)
                let at = (start + at).max(shown + Duration::from_millis(1));
                self.frame(&rgba, at)?;
                shown = at;
                match next(self) {
                    Some(f) => frame = f,
                    None => return Ok(at + long),
                }
            }
        }

        fn finish(mut self: Box<Self>, end: Duration) -> Result<(), String> {
            self.sound(end);
            // SAFETY: as in `open`; `finishWriting` waits for the file,
            // on this worker thread.
            unsafe {
                self.input.markAsFinished();
                if let Some(s) = &self.sound {
                    s.input.markAsFinished();
                }
                self.writer.endSessionAtSourceTime(time(end));
                #[allow(deprecated)]
                let done = self.writer.finishWriting();
                self.finished = true;
                if !done || self.writer.status() != AVAssetWriterStatus::Completed {
                    return Err(self.why());
                }
            }
            Ok(())
        }
    }

    impl Drop for Writer {
        fn drop(&mut self) {
            if !self.finished {
                // SAFETY: on the writer's own thread; allowed in any state.
                unsafe { self.writer.cancelWriting() };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey window with a blue square that moves across it.
    fn frame(w: usize, h: usize, k: usize) -> egui::ColorImage {
        let mut im = egui::ColorImage::filled([w, h], egui::Color32::from_gray(232));
        for y in 40..80 {
            for x in 0..40 {
                im.pixels[y * w + (20 + k * 6 + x).min(w - 1)] = egui::Color32::from_rgb(20, 104, 224);
            }
        }
        im
    }

    fn record(path: &Path, e: Encoder, scale: f32) -> Result<Saved, String> {
        record_with(path, e, scale, None, None)
    }

    fn record_with(
        path: &Path,
        e: Encoder,
        scale: f32,
        aspect: Option<f32>,
        ending: Option<Ending>,
    ) -> Result<Saved, String> {
        let mut r = Recorder::start_with(path.to_path_buf(), e, aspect, ending);
        for k in 0..30 {
            // (Still for a while in the middle.)
            let at = if (10..20).contains(&k) { 10 } else { k };
            r.give(frame(322, 201, at), Duration::from_millis(k as u64 * 100), scale, None);
        }
        r.stop_at(Duration::from_millis(3200)).wait()
    }

    const CLIP: Ending = Ending { mp4: include_bytes!("outro/ocean.mp4") };
    /// How long the clip is, and the fade before it: seconds.
    const CLIP_LONG: f64 = 70.0 / 30.0 + 0.3;

    /// Of an MP4: how long it is (seconds), the size of its picture, and
    /// whether it has a sound track. (Read from its headers: the film's,
    /// and each track's.)
    fn mp4(path: &Path) -> (f64, (u32, u32), bool) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let find = |name: &[u8]| -> Vec<usize> {
            (0..bytes.len() - 4).filter(|&k| &bytes[k..k + 4] == name).map(|k| k + 4).collect()
        };
        let be = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        // (Version 0 of each: 32-bit times.)
        let mvhd = find(b"mvhd")[0];
        assert_eq!(bytes[mvhd], 0);
        let long = be(mvhd + 16) as f64 / be(mvhd + 12) as f64;
        let size = find(b"tkhd").iter().map(|&t| (be(t + 76) >> 16, be(t + 80) >> 16)).find(|s| s.0 > 0).unwrap();
        let sound = find(b"hdlr").iter().any(|&h| &bytes[h + 8..h + 12] == b"soun");
        (long, size, sound)
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zigzag-film-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn a_gif_keeps_only_the_frames_that_change() {
        let path = scratch("lesson.gif");
        let saved = record(&path, Encoder::Gif, 1.0).unwrap();
        assert_eq!(saved.frames, 30);
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        let mut d = opts.read_info(std::fs::File::open(&path).unwrap()).unwrap();
        // (Even sides, whatever is made of the frames.)
        assert_eq!((d.width(), d.height()), (322, 200));
        let (mut n, mut long) = (0, 0u32);
        while let Some(f) = d.read_next_frame().unwrap() {
            n += 1;
            long += f.delay as u32;
            if n > 1 {
                // (After the first, only where the square was and is.)
                assert!(f.width <= 100 && f.height <= 40, "{}x{}", f.width, f.height);
            }
        }
        // (Thirty given, ten of them the same as the one before.)
        assert_eq!(n, 21);
        assert_eq!(long, 320);
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macs_encoder_writes_an_mp4() {
        let path = scratch("lesson.mp4");
        // (A Retina window: halved, to even sides.)
        let saved = record(&path, Encoder::System, 2.0).unwrap();
        assert_eq!(saved.frames, 30);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 2000, "{} bytes", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp");
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macs_encoder_ends_a_video_on_a_clip() {
        let path = scratch("lesson-ending.mp4");
        let saved = record_with(&path, Encoder::System, 2.0, None, Some(CLIP)).unwrap();
        // (The lesson's frames alone are counted.)
        assert_eq!(saved.frames, 30);
        // The lesson, the fade, the clip; in the lesson's own size; with
        // the clip's sound.
        let (long, size, sound) = mp4(&path);
        assert!((long - (3.2 + CLIP_LONG)).abs() < 0.05, "{long} s");
        assert_eq!(size, (160, 100));
        assert!(sound);
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_clip_is_as_large_as_fits_in_a_video_of_another_shape() {
        assert_eq!(system::placed(1920, 1080, 1920, 1080), [0, 0, 1920, 1080]);
        assert_eq!(system::placed(1920, 1080, 1080, 1920), [0, 656, 1080, 608]);
        assert_eq!(system::placed(1920, 1080, 1728, 1050), [0, 39, 1728, 972]);
        assert_eq!(system::placed(1920, 1080, 720, 1280), [0, 437, 720, 405]);
        // A tall video that ends on the (wide) clip.
        let path = scratch("vertical-ending.mp4");
        let saved = record_with(&path, Encoder::System, 1.0, Some(9.0 / 16.0), Some(CLIP)).unwrap();
        assert_eq!(saved.frames, 30);
        let (long, size, sound) = mp4(&path);
        assert!((long - (3.2 + CLIP_LONG)).abs() < 0.05, "{long} s");
        assert_eq!(size, (720, 1280));
        assert!(sound);
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_clip_that_cant_be_read_leaves_the_lesson_whole() {
        let path = scratch("lesson-no-ending.mp4");
        let saved = record_with(&path, Encoder::System, 2.0, None, Some(Ending { mp4: b"not a film" })).unwrap();
        assert_eq!(saved.frames, 30);
        let (long, _, sound) = mp4(&path);
        assert!((long - 3.2).abs() < 0.05, "{long} s");
        assert!(!sound);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ffmpeg_ends_a_video_on_a_clip_where_its_installed() {
        let Some(program) = ffmpeg() else { return };
        let path = scratch("lesson-ffmpeg-ending.mp4");
        let saved = record_with(&path, Encoder::Ffmpeg(program.clone()), 1.0, None, Some(CLIP)).unwrap();
        assert_eq!(saved.frames, 30);
        let (long, size, sound) = mp4(&path);
        assert!((long - (3.2 + CLIP_LONG)).abs() < 0.05, "{long} s");
        assert_eq!(size, (322, 200));
        assert!(sound);
        // (The copy the sound was put in by took the file's place.)
        assert!(!path.with_extension("sound.mp4").exists());
        // A tall one.
        let saved = record_with(&path, Encoder::Ffmpeg(program.clone()), 1.0, Some(9.0 / 16.0), Some(CLIP)).unwrap();
        assert_eq!(saved.frames, 30);
        let (long, size, sound) = mp4(&path);
        assert!((long - (3.2 + CLIP_LONG)).abs() < 0.05, "{long} s");
        assert_eq!(size, (720, 1280));
        assert!(sound);
        // And a clip that can't be read: the lesson alone, silent.
        let saved = record_with(&path, Encoder::Ffmpeg(program), 1.0, None, Some(Ending { mp4: b"not a film" })).unwrap();
        assert_eq!(saved.frames, 30);
        let (long, _, sound) = mp4(&path);
        assert!((long - 3.2).abs() < 0.05, "{long} s");
        assert!(!sound);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_gif_has_no_ending() {
        let path = scratch("lesson-ending.gif");
        let saved = record_with(&path, Encoder::Gif, 1.0, None, Some(CLIP)).unwrap();
        assert_eq!(saved.frames, 30);
        let mut d = gif::DecodeOptions::new().read_info(std::fs::File::open(&path).unwrap()).unwrap();
        let mut long = 0u32;
        while let Some(f) = d.read_next_frame().unwrap() {
            long += f.delay as u32;
        }
        assert_eq!(long, 320);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_frame_fades_to_the_ground() {
        let frame = [200u8, 100, 0, 255].repeat(4);
        assert_eq!(faded(&frame, 0), frame);
        assert_eq!(faded(&frame, FADE), [GROUND[0], GROUND[1], GROUND[2], 255].repeat(4));
        let mid = faded(&frame, 3);
        assert_eq!(mid[..4], [135, 70, 8, 255]);
    }

    #[test]
    fn ffmpeg_writes_an_mp4_where_its_installed() {
        let Some(program) = ffmpeg() else { return };
        let path = scratch("lesson-ffmpeg.mp4");
        let saved = record(&path, Encoder::Ffmpeg(program), 1.0).unwrap();
        assert_eq!(saved.frames, 30);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 2000, "{} bytes", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_video_of_a_shape_of_its_own_is_the_size_its_shared_at() {
        assert_eq!(shaped(2880, 1800, 9.0 / 16.0), (1080, 1920));
        assert_eq!(shaped(2880, 1800, 4.0 / 5.0), (1080, 1350));
        assert_eq!(shaped(1440, 900, 1.0), (1080, 1080));
        // (A window with too few pixels for that.)
        assert_eq!(shaped(1440, 900, 9.0 / 16.0), (720, 1280));
        // A recording so shaped, each frame the part of the window given.
        let path = scratch("vertical.gif");
        let mut r = Recorder::start(path.clone(), Encoder::Gif, Some(9.0 / 16.0));
        for k in 0..3 {
            let part = egui::Rect::from_min_size(egui::pos2(10.0 + k as f32, 0.0), egui::vec2(90.0, 160.0));
            r.give(frame(322, 201, k), Duration::from_millis(k as u64 * 100), 1.0, Some(part));
        }
        r.stop_at(Duration::from_millis(400)).wait().unwrap();
        let d = gif::DecodeOptions::new().read_info(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!((d.width(), d.height()), (720, 1280));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_recording_thats_cancelled_leaves_no_file() {
        let path = scratch("cancelled.gif");
        let mut r = Recorder::start(path.clone(), Encoder::Gif, None);
        r.give(frame(100, 100, 0), Duration::ZERO, 1.0, None);
        r.give(frame(100, 100, 1), Duration::from_millis(100), 1.0, None);
        r.cancel();
        // (The worker ends by itself: wait for the file to go.)
        for _ in 0..200 {
            if !path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_frame_is_the_part_of_the_window_its_given_with() {
        // A window of four quarters, each a colour.
        let (w, h) = (200, 100);
        let mut im = egui::ColorImage::filled([w, h], egui::Color32::BLACK);
        let colours = [[250, 0, 0], [0, 250, 0], [0, 0, 250], [250, 250, 250]];
        for y in 0..h {
            for x in 0..w {
                let c = colours[(y >= h / 2) as usize * 2 + (x >= w / 2) as usize];
                im.pixels[y * w + x] = egui::Color32::from_rgb(c[0], c[1], c[2]);
            }
        }
        let at = |out: &[u8], ow: usize, x: usize, y: usize| [out[(y * ow + x) * 4], out[(y * ow + x) * 4 + 1], out[(y * ow + x) * 4 + 2]];
        // All of it, at half size: the quarters where they were.
        let all = fit(&im, [0.0, 0.0, 200.0, 100.0], 100, 50);
        assert_eq!(at(&all, 100, 10, 10), colours[0]);
        assert_eq!(at(&all, 100, 90, 10), colours[1]);
        assert_eq!(at(&all, 100, 10, 40), colours[2]);
        assert_eq!(at(&all, 100, 90, 40), colours[3]);
        // Its lower right quarter alone fills the frame, pixel for pixel.
        let part = fit(&im, [100.0, 50.0, 100.0, 50.0], 100, 50);
        assert!(part.chunks_exact(4).all(|p| p == [250, 250, 250, 255]));
        // A part that straddles the middle, larger than life: the colours
        // meet half way across.
        let mid = fit(&im, [75.0, 0.0, 50.0, 25.0], 100, 50);
        assert_eq!(at(&mid, 100, 20, 25), colours[0]);
        assert_eq!(at(&mid, 100, 80, 25), colours[1]);
        // A part past the picture's edge is the edge again, not a crash.
        let past = fit(&im, [150.0, 50.0, 100.0, 50.0], 100, 50);
        assert_eq!(at(&past, 100, 99, 49), colours[3]);
    }

    #[test]
    fn the_file_is_named_for_what_can_be_made() {
        let (p, e) = encoder_for(Path::new("/x/lesson.gif"));
        assert_eq!((p.as_path(), e), (Path::new("/x/lesson.gif"), Encoder::Gif));
        let (p, e) = encoder_for(Path::new("/x/lesson"));
        match e {
            Encoder::Gif => assert_eq!(p, Path::new("/x/lesson.gif")),
            _ => assert_eq!(p, Path::new("/x/lesson.mp4")),
        }
    }
}
