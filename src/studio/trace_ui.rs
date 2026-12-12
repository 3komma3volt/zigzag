//! The Trace Image window: open, drop or place a PNG/JPEG logo and it is
//! traced into stitchable shapes (VectorCraft's Image Trace), with a live
//! preview while you choose colours, size and how lines are sewn. A photo
//! can be sewn as a photo instead ([`zigzag::photo`]): its light and dark
//! in rows of one thread. It comes into the design as a photo object,
//! its picture with it, to be resized and set otherwise there.

use crate::app::Studio;
use crate::theme::{self, space};
use eframe::egui::{self, Color32, Key, Vec2};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use zigzag::photo::{FlashOptions, LIGHT_THREAD, Photo};
use zigzag::trace::{Image, TraceOptions, Traced};
use zigzag::{i18n::tr, tr, trn};

/// Open the trace as a new design, or place it in this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Open,
    Place,
}

/// What the image is made into: shapes to stitch, or a photo's stitches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Shapes,
    Photo,
}

/// What the window made of the image.
#[derive(Clone, Debug)]
pub enum Made {
    Shapes(Traced),
    Photo(Photo),
}

impl Made {
    fn svg(&self) -> &str {
        match self {
            Made::Shapes(t) => &t.svg,
            Made::Photo(p) => &p.svg,
        }
    }
}

/// Everything what's made depends on.
#[derive(Clone, PartialEq)]
struct Want {
    mode: Mode,
    opts: TraceOptions,
    threads: Option<crate::palettes::Source>,
    flash: FlashOptions,
}

type Done = (u64, Result<(Made, egui::ColorImage), String>);

/// What the preview shows a photo on when the document's cloth isn't the
/// kind chosen for it (light thread on light cloth wouldn't show).
const DARK_CLOTH: [u8; 3] = [0x2b, 0x2d, 0x33];
const LIGHT_CLOTH: [u8; 3] = [0xec, 0xe7, 0xdc];

fn is_dark(c: [u8; 3]) -> bool {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]) < 100.0
}

pub struct TraceUi {
    pub path: PathBuf,
    pub name: String,
    pub target: Target,
    /// The file as it was read: what a photo keeps in its design.
    bytes: Vec<u8>,
    image: Arc<Image>,
    /// The image read as a photo is (its tones, by cell): made once, on
    /// the first trace in Photo, off the window's thread.
    picture: Arc<std::sync::OnceLock<zigzag::photo::Picture>>,
    pub mode: Mode,
    /// For shapes; its width is the photo's too.
    pub opts: TraceOptions,
    /// For a photo.
    pub flash: FlashOptions,
    /// The threads the traced colours become: a chart or one of your
    /// palettes; none keeps the picture's own colours.
    pub threads: Option<crate::palettes::Source>,
    /// Lock the height to the width (aspect kept): height from width.
    aspect: f64,
    pub result: Option<Result<Made, String>>,
    preview: Option<egui::TextureHandle>,
    original: Option<egui::TextureHandle>,
    show_original: bool,
    /// The options of the trace running now, and how far the request count is.
    running: Option<(u64, Receiver<Done>)>,
    /// When it started (the window's clock, in seconds).
    started: f64,
    /// What sewing the traced shapes comes to, worked out after the trace
    /// (a plan takes longer): thread changes and trims, for request `n`.
    counting: Option<Receiver<(u64, (usize, usize))>>,
    counts: Option<(u64, (usize, usize))>,
    asked: u64,
    shown: u64,
    traced: Option<Want>,
}

impl TraceUi {
    fn want(&self) -> Want {
        let mut flash = self.flash.clone();
        flash.width_mm = self.opts.width_mm;
        if flash.dark_fabric {
            flash.thread = LIGHT_THREAD;
        }
        Want {
            mode: self.mode,
            opts: self.opts.clone(),
            threads: self.threads,
            flash,
        }
    }
}

const PREVIEW: Vec2 = Vec2::new(380.0, 300.0);

/// How long (in seconds) a new preview is worked on, with the last one
/// still showing, before the window says so: a quick one just appears, and
/// nothing flashes while a bar is dragged.
const SAY_AFTER: f64 = 0.3;

/// The pill in the middle of the picture while it's worked on: a spinner
/// and what's being done. In colors of its own, as it lies on cloth of any
/// color (in the theme's, it was white on white cloth in dark mode).
fn working(painter: &egui::Painter, at: egui::Pos2, label: &str, time: f64) {
    let galley = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), Color32::WHITE);
    let size = Vec2::new(galley.size().x + 44.0, 28.0);
    let r = egui::Rect::from_center_size(at, size);
    painter.rect_filled(r, size.y / 2.0, Color32::from_black_alpha(190));
    crate::agent::spinner(painter, egui::pos2(r.left() + 17.0, at.y), 5.5, Color32::WHITE, time);
    painter.galley(egui::pos2(r.left() + 30.0, at.y - galley.size().y / 2.0), galley, Color32::WHITE);
}

/// Of `n` thread colors, how many swatches the row under the picture
/// shows, and how many more it says there are ("+87"): as many as fit in
/// the picture's width.
fn swatches_shown(n: usize) -> (usize, usize) {
    let each = theme::LIST_SWATCH + space::XS;
    let fit = (PREVIEW.x / each).floor() as usize;
    if n <= fit {
        (n, 0)
    } else {
        // (Room at the end for the count.)
        let shown = fit.saturating_sub(3);
        (shown, n - shown)
    }
}

/// Draw SVG text into an image that fits `max` (for the preview).
fn rasterize(svg: &str, max: Vec2) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let size = tree.size();
    // Twice the window size, so it's sharp on a Retina screen.
    let s = ((max.x * 2.0) / size.width()).min((max.y * 2.0) / size.height());
    let (w, h) = (
        (size.width() * s).ceil().max(1.0) as u32,
        (size.height() * s).ceil().max(1.0) as u32,
    );
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(s, s),
        &mut pm.as_mut(),
    );
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pm.data(),
    ))
}

/// Draw photo stitch runs straight onto a pixmap (avoiding multi-MB SVG XML
/// serialization and `usvg` parsing during live slider drags).
fn rasterize_photo(
    runs: &[Vec<zigzag::geom::P>],
    width_mm: f64,
    height_mm: f64,
    thread: [u8; 3],
    max: Vec2,
) -> Option<egui::ColorImage> {
    use resvg::tiny_skia;
    if !(width_mm > 0.0 && height_mm > 0.0) {
        return None;
    }
    let (sw, sh) = (width_mm as f32, height_mm as f32);
    let s = ((max.x * 2.0) / sw).min((max.y * 2.0) / sh);
    let (w, h) = (
        (sw * s).ceil().max(1.0) as u32,
        (sh * s).ceil().max(1.0) as u32,
    );
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    let mut pb = tiny_skia::PathBuilder::new();
    let k = s / 10.0;
    for run in runs {
        let Some((first, rest)) = run.split_first() else {
            continue;
        };
        pb.move_to(first.x as f32 * k, first.y as f32 * k);
        for p in rest {
            pb.line_to(p.x as f32 * k, p.y as f32 * k);
        }
    }
    if let Some(path) = pb.finish() {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(thread[0], thread[1], thread[2], 255);
        paint.anti_alias = true;
        // (As the stitches are drawn in the SVG preview: 0.4 mm, plain ends.)
        let stroke = tiny_skia::Stroke {
            width: (0.4 * s).max(0.8),
            ..Default::default()
        };
        pm.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pm.data(),
    ))
}

/// A smaller copy of the image for showing it (box-filtered).
pub(crate) fn thumbnail(img: &Image, max: Vec2) -> egui::ColorImage {
    let (w, h) = img.size();
    let s = ((max.x * 2.0) / w as f32)
        .min((max.y * 2.0) / h as f32)
        .min(1.0);
    let (tw, th) = (
        ((w as f32 * s).round() as usize).max(1),
        ((h as f32 * s).round() as usize).max(1),
    );
    let rgba = img.rgba();
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        let (y0, y1) = (
            ty * h as usize / th,
            ((ty + 1) * h as usize / th).max(ty * h as usize / th + 1),
        );
        for tx in 0..tw {
            let (x0, x1) = (
                tx * w as usize / tw,
                ((tx + 1) * w as usize / tw).max(tx * w as usize / tw + 1),
            );
            let mut acc = [0u32; 4];
            let mut n = 0;
            for y in y0..y1.min(h as usize) {
                for x in x0..x1.min(w as usize) {
                    let i = (y * w as usize + x) * 4;
                    for k in 0..4 {
                        acc[k] += rgba[i + k] as u32;
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            out.extend(acc.iter().map(|v| (v / n) as u8));
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([tw, th], &out)
}

/// An image file's bytes as a design keeps them (`data:image/…;base64`):
/// the file itself where an SVG can hold its kind, else `image`, what was
/// decoded from it, as a PNG (a BMP or TIFF).
fn embedded(bytes: &[u8], image: &Image) -> Arc<str> {
    use base64::Engine;
    let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    };
    let png;
    let (kind, data) = match kind {
        Some(kind) => (kind, bytes),
        None => {
            let (width, height) = image.size();
            png = vectorcraft_trace::Raster { width, height, rgba: image.rgba().to_vec() }.encode_png();
            ("png", png.as_slice())
        }
    };
    format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(data)).into()
}

/// The Photo side's options: `width_mm` wide (the shapes' width too),
/// `aspect` times as tall.
fn photo_options(ui: &mut egui::Ui, width_mm: &mut f64, fl: &mut FlashOptions, aspect: f64) {
    theme::form(ui, "photo-form", |f| {
        f.row(tr("Width"), |ui, l| {
            ui.add(crate::units::drag_mm(width_mm, 5.0..=400.0, 0.5))
                .labelled_by(l);
            theme::caption(ui, format!("× {}", crate::units::fmt_mm(*width_mm * aspect)));
        });
        f.row(tr("Angle"), |ui, l| {
            // (A bar and its value, as a fill's angle has in the Stitch panel.)
            ui.add(egui::Slider::new(&mut fl.angle, -90.0..=90.0).show_value(false).step_by(1.0))
                .labelled_by(l);
            ui.add(egui::DragValue::new(&mut fl.angle).range(-90.0..=90.0).speed(1.0).fixed_decimals(0).suffix("°"));
        });
        // (As the Stitch panel has it: "Row spacing" was wider than the
        // labels' column in four languages.)
        f.row(tr("Spacing"), |ui, l| {
            ui.add(crate::units::drag_mm(&mut fl.spacing_mm, zigzag::photo::SPACING_MM, 0.05))
                .labelled_by(l);
        });
        f.row(tr("Contrast"), |ui, l| {
            ui.add(egui::Slider::new(&mut fl.contrast, -100.0..=100.0).show_value(false)).labelled_by(l);
        });
        f.row(tr("Fabric"), |ui, _| {
            theme::segmented(
                ui,
                "photo-fabric",
                &mut fl.dark_fabric,
                &[(false, tr("Light")), (true, tr("Dark"))],
            );
        });
    });
    ui.add_space(space::S);
    ui.checkbox(&mut fl.remove_background, tr("Remove background"));
    // (How much of the photo counts as its background: more, for one
    // that isn't quite plain; less, when it takes the subject too.)
    theme::form(ui, "photo-background", |f| {
        if fl.remove_background {
            f.row(tr("Tolerance"), |ui, l| {
                ui.add(egui::Slider::new(&mut fl.background_tolerance, 0.0..=1.0).show_value(false))
                    .labelled_by(l);
            });
        }
    });
    ui.add_space(space::S);
    theme::caption(
        ui,
        tr("One thread in rows across the photo: wide where it's dark, a single line where it's light. Resize it or change these in the Stitch panel, and it's sewn again."),
    );
}

/// A picture file being read, on a thread of its own.
pub struct Reading {
    path: PathBuf,
    target: Target,
    rx: Receiver<std::io::Result<Vec<u8>>>,
}

impl Studio {
    /// Start tracing an image file (from Open, a drop or Place): read off
    /// the window's thread, then traced in the Trace Image window. (A file
    /// in iCloud that isn't downloaded yet is fetched as it's read, which
    /// can take minutes: the app carries on meanwhile.)
    pub fn open_image(&mut self, path: &Path, target: Target) {
        let (tx, rx) = channel();
        let read = path.to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(std::fs::read(&read));
        });
        self.reading_image = Some(Reading { path: path.to_path_buf(), target, rx });
        self.ws.status = tr!("Reading {file}…", file = path.display());
    }

    /// The picture being read, once it's read: opened in the window.
    fn image_read(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.reading_image else { return };
        let bytes = match r.rx.try_recv() {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => {
                self.ws.status = tr!("Couldn't read {file}: {error}", file = r.path.display(), error = e);
                self.reading_image = None;
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.reading_image = None;
                return;
            }
        };
        let Some(Reading { path, target, .. }) = self.reading_image.take() else { return };
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.open_image_bytes(&path, name, bytes, target);
    }

    /// Start tracing a picture pasted from another app (⌘V with an image
    /// on the clipboard): placed in the design, as Place does with a file,
    /// once it's traced or sewn as a photo in the window.
    pub fn open_pasted_image(&mut self, img: &egui::ColorImage) {
        let [w, h] = img.size;
        if w == 0 || h == 0 {
            return;
        }
        let png = vectorcraft_trace::Raster::from_fn(w as u32, h as u32, |x, y| {
            img.pixels[y as usize * w + x as usize].to_srgba_unmultiplied()
        })
        .encode_png();
        let name = tr("Pasted image").to_string();
        self.open_image_bytes(Path::new(&name), name.clone(), png, Target::Place);
    }

    /// Start tracing an image, its file's bytes as read (`path`, for what
    /// the window says it is).
    fn open_image_bytes(&mut self, path: &Path, name: String, bytes: Vec<u8>, target: Target) {
        let image = match Image::decode(&bytes) {
            Ok(i) => i,
            Err(e) => {
                self.ws.status = tr!("Couldn't open {file}: {error}", file = path.display(), error = format!("{e:#}"));
                return;
            }
        };
        let (w, h) = image.size();
        let aspect = h as f64 / w.max(1) as f64;
        // Threads: the chart chosen in Settings (My Charts), when there is
        // one; else the picture's own colours.
        let threads = (!self.prefs.my_charts.is_empty())
            .then(|| crate::palettes::Source::Chart(self.chart_in_use()));
        // As big as fits 80% of the hoop.
        let opts = TraceOptions {
            width_mm: image.width_for(self.hoop_dims()),
            ..TraceOptions::default()
        };
        self.trace = Some(TraceUi {
            path: path.to_path_buf(),
            name,
            target,
            bytes,
            image: Arc::new(image),
            picture: Arc::default(),
            mode: Mode::Shapes,
            opts,
            flash: FlashOptions {
                dark_fabric: is_dark(self.ed.doc.settings.cloth),
                ..FlashOptions::default()
            },
            threads,
            aspect,
            result: None,
            preview: None,
            original: None,
            show_original: false,
            running: None,
            started: 0.0,
            counting: None,
            counts: None,
            asked: 0,
            shown: 0,
            traced: None,
        });
        self.ws.status = tr!("Tracing {file}…", file = path.display());
    }

    fn trace_threads(&self, source: crate::palettes::Source) -> Vec<[u8; 3]> {
        self.palettes
            .colors(source, crate::threads::Brand::Brother)
            .iter()
            .map(|&(c, _)| c)
            .collect()
    }

    /// Keep the trace up to date with the options (one at a time, in the background).
    fn trace_work(&mut self, ctx: &egui::Context) {
        let Some(t) = self.trace.as_mut() else {
            return;
        };
        if let Some(rx) = &t.counting {
            match rx.try_recv() {
                Ok(done) => {
                    t.counts = Some(done);
                    t.counting = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(_) => t.counting = None,
            }
        }
        if let Some((n, rx)) = &t.running {
            match rx.try_recv() {
                Ok((n, done)) => {
                    t.running = None;
                    t.shown = n;
                    match done {
                        Ok((made, img)) => {
                            t.preview = Some(ctx.load_texture(
                                "trace-preview",
                                img,
                                egui::TextureOptions::LINEAR,
                            ));
                            t.result = Some(Ok(made));
                        }
                        Err(e) => {
                            t.preview = None;
                            t.result = Some(Err(e));
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    let _ = n;
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    return;
                }
                Err(_) => t.running = None,
            }
        }
        let want = t.want();
        if t.traced.as_ref() == Some(&want) {
            return;
        }
        let threads = match want.threads {
            Some(source) if want.mode == Mode::Shapes => self.trace_threads(source),
            _ => Vec::new(),
        };
        let settings = self.ed.doc.settings.clone();
        let Some(t) = self.trace.as_mut() else {
            return;
        };
        t.traced = Some(want.clone());
        t.asked += 1;
        let n = t.asked;
        let mut opts = want.opts;
        opts.threads = threads;
        let image = t.image.clone();
        let picture = t.picture.clone();
        let (tx, rx) = channel();
        let (count_tx, count_rx) = channel();
        t.counting = (want.mode == Mode::Shapes).then_some(count_rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let r = match want.mode {
                Mode::Shapes => zigzag::trace::trace(&image, &opts)
                    .map(Made::Shapes)
                    .map_err(|e| format!("{e:#}"))
                    .and_then(|m| {
                        let img = rasterize(m.svg(), PREVIEW).ok_or(tr("couldn't draw the preview"))?;
                        Ok((m, img))
                    }),
                Mode::Photo => {
                    let pic = picture.get_or_init(|| zigzag::photo::Picture::of(&image));
                    zigzag::photo::flash_preview(pic, &want.flash)
                        .map_err(|e| format!("{e:#}"))
                        .and_then(|(p, runs)| {
                            let img = rasterize_photo(&runs, p.width_mm, p.height_mm, p.thread, PREVIEW)
                                .ok_or(tr("couldn't draw the preview"))?;
                            Ok((Made::Photo(p), img))
                        })
                }
            };
            // The shapes' plan, for what sewing them comes to, after the
            // picture's shown (sent on: a later request may be waiting).
            let svg = match &r {
                Ok((Made::Shapes(t), _)) => Some(t.svg.clone()),
                _ => None,
            };
            let _ = tx.send((n, r));
            repaint.request_repaint();
            if let Some(svg) = svg
                && let Ok(mut doc) = zigzag::document::Document::from_svg(&svg, "trace", None)
            {
                doc.settings = settings;
                let d = doc.plan();
                let _ = count_tx.send((n, (d.blocks.len().saturating_sub(1), d.trim_count())));
                repaint.request_repaint();
            }
        });
        t.running = Some((n, rx));
        t.started = ctx.input(|i| i.time);
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    /// The Trace Image window is open and still tracing (or about to,
    /// an option having changed): its result isn't there to place yet.
    pub(crate) fn trace_busy(&self) -> bool {
        self.reading_image.is_some()
            || self
                .trace
                .as_ref()
                .is_some_and(|t| t.running.is_some() || t.traced.as_ref() != Some(&t.want()))
    }

    /// The Trace Image window.
    pub fn trace_window(&mut self, ctx: &egui::Context) {
        self.image_read(ctx);
        self.open_fetched(ctx);
        self.auto_fix_done(ctx);
        if self.trace.is_none() {
            return;
        }
        self.trace_work(ctx);
        // (A field being typed in takes Enter: asked before the fields are
        // drawn, as one gives up its focus on the Enter that ends it.)
        let typing = ctx.egui_wants_keyboard_input();
        // What the traced colours may become: the picture's own, a chart
        // of My Charts (every chart when none is chosen), or your palettes.
        let thread_choices: Vec<(Option<crate::palettes::Source>, String)> =
            std::iter::once((None, tr("Picture's colors").to_string()))
                .chain(
                    crate::threads::Brand::shown()
                        .into_iter()
                        .map(|b| (Some(crate::palettes::Source::Chart(b)), b.chart_name().to_string())),
                )
                .chain(
                    self.palettes
                        .mine
                        .iter()
                        .enumerate()
                        .map(|(k, p)| (Some(crate::palettes::Source::Mine(k)), p.name.clone())),
                )
                .collect();
        let cloth = self.ed.doc.settings.cloth;
        let Some(t) = self.trace.as_mut() else {
            return;
        };
        if t.original.is_none() {
            t.original = Some(ctx.load_texture(
                "trace-original",
                thumbnail(&t.image, PREVIEW),
                egui::TextureOptions::LINEAR,
            ));
        }
        let mut open = true;
        let (mut ok, mut cancel) = (false, false);
        let busy = t.running.is_some();
        egui::Window::new(tr("Trace Image"))
            .id(egui::Id::unique("trace-image-window"))
            .title_frame(crate::theme::title_frame(ctx))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            // (Opens under the toolbar, in the middle; then it's wherever
            // it's dragged, kept on screen.)
            .pivot(egui::Align2::CENTER_TOP)
            .default_pos(egui::pos2(ctx.content_rect().center().x, 80.0))
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = space::M;
                    // Preview.
                    ui.vertical(|ui| {
                        theme::segmented(
                            ui,
                            "trace-view",
                            &mut t.show_original,
                            &[
                                (false, if t.mode == Mode::Photo { tr("Stitched") } else { tr("Traced") }),
                                (true, tr("Original")),
                            ],
                        );
                        ui.add_space(space::S);
                        let (r, _) = ui.allocate_exact_size(PREVIEW, egui::Sense::hover());
                        let p = theme::pal_ui(ui);
                        // On the hat's color (Document › Preview on), as it will sew:
                        // but a photo for dark cloth on dark, for light on light.
                        let cloth = match (t.mode, t.flash.dark_fabric) {
                            (Mode::Photo, dark) if dark != is_dark(cloth) && !t.show_original => {
                                if dark { DARK_CLOTH } else { LIGHT_CLOTH }
                            }
                            _ => cloth,
                        };
                        ui.painter().rect_filled(r, 6.0, Color32::from_rgb(cloth[0], cloth[1], cloth[2]));
                        // (Nothing made of it yet: the picture itself, faint, rather
                        // than bare cloth for the seconds a big one takes.)
                        let first = busy && !t.show_original && t.preview.is_none();
                        let tex = if t.show_original || first { t.original.as_ref() } else { t.preview.as_ref() };
                        if let Some(tex) = tex {
                            let size = tex.size_vec2();
                            let s = (PREVIEW.x / size.x).min(PREVIEW.y / size.y);
                            let img = egui::Rect::from_center_size(r.center(), size * s);
                            ui.painter().image(
                                tex.id(),
                                img,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                if first { Color32::from_white_alpha(90) } else { Color32::WHITE },
                            );
                        }
                        let time = ui.input(|i| i.time);
                        if busy && !t.show_original && (first || time - t.started >= SAY_AFTER) {
                            // (Painted, not put: put there, the rows under the
                            // picture went up under it, and the window with them.)
                            let doing = if t.mode == Mode::Photo { tr("Stitching the preview…") } else { tr("Tracing…") };
                            working(ui.painter(), r.center(), doing, time);
                        }
                        ui.add_space(space::S);
                        let line = match &t.result {
                            Some(Ok(Made::Photo(p))) => {
                                let mut parts = vec![
                                    trn!("{n} color", "{n} colors", n = 1),
                                    trn!("{count} stitch", "{count} stitches", n = p.stitches, count = crate::sew::n(p.stitches)),
                                ];
                                // (None, unless its background's gone and
                                // what's left is in pieces.)
                                if p.trims > 0 {
                                    parts.push(trn!("{n} trim", "{n} trims", n = p.trims));
                                }
                                parts.push(tr!("about {minutes} min", minutes = (p.stitches as f64 / crate::app::SPM).ceil() as u64));
                                parts.join(" · ")
                            }
                            Some(Ok(Made::Shapes(r))) => {
                                let mut parts = vec![
                                    trn!("{n} color", "{n} colors", n = r.colors.len()),
                                    trn!("{n} shape", "{n} shapes", n = r.shapes),
                                ];
                                if r.lines > 0 {
                                    parts.push(trn!("{n} line", "{n} lines", n = r.lines));
                                }
                                // What sewing it comes to (once planned).
                                if let Some((n, (changes, trims))) = t.counts
                                    && n == t.shown
                                {
                                    parts.push(trn!("{n} thread change", "{n} thread changes", n = changes));
                                    parts.push(trn!("{n} trim", "{n} trims", n = trims));
                                }
                                // (How it was traced: a table in zigzag::trace.)
                                parts.push(tr(r.method).to_string());
                                parts.join(" · ")
                            }
                            Some(Err(e)) => e.clone(),
                            None => tr("Tracing…").into(),
                        };
                        // (No wider than the picture, however much there is to say
                        // or however many colors a photo comes to: cut short,
                        // whole on hover. The window is as wide as its widest
                        // row, and a row of a hundred swatches was off the screen.)
                        ui.allocate_ui(Vec2::new(PREVIEW.x, 14.0), |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(line).size(11.0).color(p.secondary))
                                    .truncate(),
                            );
                        });
                        // The thread colors (a row kept even while tracing, so nothing moves).
                        ui.horizontal(|ui| {
                            ui.set_min_height(theme::LIST_SWATCH);
                            ui.spacing_mut().item_spacing.x = space::XS;
                            let colors: &[[u8; 3]] = match &t.result {
                                Some(Ok(Made::Shapes(r))) => &r.colors,
                                Some(Ok(Made::Photo(p))) => std::slice::from_ref(&p.thread),
                                _ => &[],
                            };
                            {
                                let (shown, more) = swatches_shown(colors.len());
                                for c in &colors[..shown] {
                                    let (sw, _) = ui.allocate_exact_size(Vec2::splat(theme::LIST_SWATCH), egui::Sense::hover());
                                    ui.painter().rect_filled(sw, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
                                    ui.painter().rect_stroke(sw, 3.0, egui::Stroke::new(1.0, p.separator), egui::StrokeKind::Inside);
                                }
                                if more > 0 {
                                    theme::caption(ui, tr!("+{n}", n = more));
                                }
                            }
                        });
                    });
                    // Options.
                    ui.vertical(|ui| {
                        ui.set_width(280.0);
                        theme::segmented(
                            ui,
                            "trace-mode",
                            &mut t.mode,
                            &[(Mode::Shapes, tr("Shapes")), (Mode::Photo, tr("Photo"))],
                        );
                        ui.add_space(space::S);
                        if t.mode == Mode::Photo {
                            photo_options(ui, &mut t.opts.width_mm, &mut t.flash, t.aspect);
                            return;
                        }
                        let o = &mut t.opts;
                        theme::form(ui, "trace-form", |f| {
                            f.row(tr("Colors"), |ui, l| {
                                let label = |n: u32| if n == 0 { tr("Auto").to_string() } else { n.to_string() };
                                egui::ComboBox::from_id_salt("trace-colors")
                                    .width(80.0)
                                    .selected_text(label(o.colors))
                                    .show_ui(ui, |ui| {
                                        for n in [0, 2, 3, 4, 5, 6, 7, 8, 10] {
                                            ui.selectable_value(&mut o.colors, n, label(n));
                                        }
                                    })
                                    .response
                                    .labelled_by(l);
                            });
                            f.row(tr("Threads"), |ui, l| {
                                let name = |s: Option<crate::palettes::Source>| {
                                    thread_choices
                                        .iter()
                                        .find(|(c, _)| *c == s)
                                        .map(|(_, n)| n.clone())
                                        .unwrap_or_default()
                                };
                                egui::ComboBox::from_id_salt("trace-threads")
                                    .width(ui.available_width())
                                    .height(360.0)
                                    .selected_text(name(t.threads))
                                    .truncate()
                                    .show_ui(ui, |ui| {
                                        for (k, (c, n)) in thread_choices.iter().enumerate() {
                                            // (The picture's own, the charts, your palettes.)
                                            if k == 1
                                                || matches!(c, Some(crate::palettes::Source::Mine(0)))
                                            {
                                                ui.separator();
                                            }
                                            ui.selectable_value(&mut t.threads, *c, n);
                                        }
                                    })
                                    .response
                                    .labelled_by(l);
                            });
                            f.row(tr("Width"), |ui, l| {
                                ui.add(crate::units::drag_mm(&mut o.width_mm, 5.0..=400.0, 0.5))
                                    .labelled_by(l);
                                theme::caption(ui, format!("× {}", crate::units::fmt_mm(o.width_mm * t.aspect)));
                            });
                            f.row(tr("Detail"), |ui, l| {
                                ui.add(egui::Slider::new(&mut o.detail, 0.0..=100.0).show_value(false)).labelled_by(l);
                            });
                            f.row(tr("Ignore specks"), |ui, l| {
                                ui.add(crate::units::drag_mm(&mut o.speckle_mm, 0.0..=10.0, 0.05))
                                    .labelled_by(l);
                            });
                        });
                        ui.add_space(space::S);
                        ui.spacing_mut().item_spacing.y = space::S;
                        ui.checkbox(&mut o.remove_background, tr("Remove white background"));
                        ui.checkbox(&mut o.lines, tr("Sew thin lines as lines"));
                        ui.checkbox(&mut o.sewing_order, tr("Order for sewing")).on_hover_text(tr(
                            "Areas first, then outlines, then the border, each thread in one go and its pieces one object: fewer thread changes and trims. Off: every traced piece its own object, in the order traced: the most detail, and more changes and trims.",
                        ));
                        theme::form(ui, "trace-lines", |f| {
                            if o.lines {
                                f.row(tr("Up to"), |ui, l| {
                                    ui.add(egui::DragValue::new(&mut o.line_width_mm).range(0.3..=5.0).speed(0.05).fixed_decimals(1).suffix(format!(" {}", tr("mm wide"))))
                                        .labelled_by(l);
                                });
                            }
                        });
                        ui.add_space(space::S);
                        theme::caption(
                            ui,
                            tr("Flat logos trace best: a few solid colors, crisp edges. Photos are posterized."),
                        );

                    });
                });
                ui.add_space(space::M);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let accent = theme::pal_ui(ui).accent;
                        let ready = matches!(t.result, Some(Ok(_)))
                            && t.running.is_none()
                            && t.traced.as_ref() == Some(&t.want());
                        let label = match t.target {
                            Target::Open => tr("Open"),
                            Target::Place => tr("Place"),
                        };
                        ok = ui
                            .add_enabled(
                                ready,
                                egui::Button::new(egui::RichText::new(label).color(Color32::WHITE)).fill(accent),
                            )
                            .clicked()
                            || (ready
                                && !typing
                                && ui.input(|i| i.key_pressed(Key::Enter)));
                        cancel = ui.button(tr("Cancel")).clicked();
                    },
                );
            });
        if ok {
            if let Some(t) = self.trace.take()
                && let Some(Ok(made)) = &t.result
            {
                self.finish_trace(made, &t);
            }
        } else if cancel || !open {
            self.trace = None;
            self.ws.status = tr("Trace canceled.").into();
        }
    }

    fn finish_trace(&mut self, made: &Made, t: &TraceUi) {
        let (path, name, target) = (t.path.as_path(), t.name.as_str(), t.target);
        let what = match made {
            Made::Shapes(r) => tr!(
                "{file} ({colors}, {objects})",
                file = path.display(),
                colors = trn!("{n} color", "{n} colors", n = r.colors.len()),
                objects = trn!("{n} object", "{n} objects", n = r.shapes + r.lines)
            ),
            Made::Photo(p) => tr!(
                "{file} ({stitches})",
                file = path.display(),
                stitches = trn!("{count} stitch", "{count} stitches", n = p.stitches, count = crate::sew::n(p.stitches))
            ),
        };
        // A photo comes in as an object that keeps its picture: the frame
        // it was sized to here, sewn as it was set here.
        if let Made::Photo(_) = made {
            let flash = t.want().flash;
            let size = (flash.width_mm, flash.width_mm * t.aspect);
            let picture = embedded(&t.bytes, &t.image);
            let add = |d: &mut zigzag::document::Document| {
                d.add_photo(picture, size, (0.0, 0.0), &flash.params(), flash.thread)
            };
            match target {
                Target::Open => {
                    let mut doc = zigzag::document::Document::empty();
                    doc.name = name.to_string();
                    // In the hoop it was sized for (`open_image`), which
                    // needn't be the usual one.
                    doc.settings.hoop = self.hoop_dims();
                    match add(&mut doc) {
                        Ok(_) => {
                            self.open_document(doc);
                            self.ws.status = tr!("Traced {what}. Save to keep it as SVG.", what = what);
                        }
                        Err(e) => self.ws.status = tr!("Couldn't open the trace: {error}", error = format!("{e:#}")),
                    }
                }
                Target::Place => {
                    let mut added = Vec::new();
                    match self.structural(|d| {
                        added.push(add(d)?);
                        Ok(())
                    }) {
                        Ok(()) => {
                            self.set_selection(&added);
                            self.ws.status = tr!("Placed traced {what}.", what = what);
                        }
                        Err(e) => self.ws.status = tr!("Couldn't place the trace: {error}", error = format!("{e:#}")),
                    }
                }
            }
            return;
        }
        let svg = made.svg();
        match target {
            Target::Open => match zigzag::document::Document::from_svg(svg, name, None) {
                Ok(mut doc) => {
                    // In the hoop it was sized for (`open_image`), which
                    // needn't be the usual one.
                    doc.settings.hoop = self.hoop_dims();
                    self.open_document(doc);
                    self.ws.status = tr!("Traced {what}. Save to keep it as SVG.", what = what);
                }
                Err(e) => self.ws.status = tr!("Couldn't open the trace: {error}", error = format!("{e:#}")),
            },
            Target::Place => {
                let mut added = Vec::new();
                match self.structural(|d| {
                    added = d.add_svg(svg, zigzag::document::Placement::default())?;
                    Ok(())
                }) {
                    Ok(()) => {
                        self.set_selection(&added);
                        self.ws.status = tr!("Placed traced {what}.", what = what);
                    }
                    Err(e) => self.ws.status = tr!("Couldn't place the trace: {error}", error = format!("{e:#}")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn logo_png(dir: &Path) -> PathBuf {
        let png = vectorcraft_trace::Raster::from_fn(160, 80, |x, y| {
            let (fx, fy) = (x as f64 - 56.0, y as f64 - 40.0);
            if fx * fx + fy * fy < 24.0 * 24.0 {
                [220, 30, 40, 255]
            } else if (110..140).contains(&x) && (16..64).contains(&y) {
                [20, 60, 200, 255]
            } else {
                [255, 255, 255, 255]
            }
        })
        .encode_png();
        let path = dir.join("logo.png");
        std::fs::write(&path, png).unwrap();
        path
    }

    /// Open a picture in the window, once it's read.
    fn open(h: &mut Harness<'_, Studio>, path: &Path, target: Target) {
        h.state_mut().open_image(path, target);
        for _ in 0..300 {
            h.run_steps(1);
            if h.state().reading_image.is_none() {
                assert!(h.state().trace.is_some(), "{}", h.state().ws.status);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the picture was never read");
    }

    fn wait_for_trace(h: &mut Harness<'_, Studio>) {
        for _ in 0..600 {
            h.run_steps(1);
            let t = h.state().trace.as_ref().unwrap();
            let current = t.traced.as_ref() == Some(&t.want());
            if current && t.running.is_none() && t.shown == t.asked && t.result.is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the trace never finished");
    }

    /// The shapes the window has traced.
    fn traced(h: &Harness<'_, Studio>) -> Traced {
        match h.state().trace.as_ref().unwrap().result.clone().unwrap().unwrap() {
            Made::Shapes(t) => t,
            Made::Photo(_) => panic!("stitched as a photo"),
        }
    }

    /// A picture that shades from dark to light, with a dark disc in it.
    fn photo_png(dir: &Path) -> PathBuf {
        let png = vectorcraft_trace::Raster::from_fn(200, 150, |x, y| {
            let (fx, fy) = (x as f64 - 140.0, y as f64 - 75.0);
            let v = if fx * fx + fy * fy < 30.0 * 30.0 { 25 } else { (40 + x) as u8 };
            [v, v, v, 255]
        })
        .encode_png();
        let path = dir.join("portrait.png");
        std::fs::write(&path, png).unwrap();
        path
    }

    /// A picture pasted from another app opens the window, and placed as a
    /// photo it keeps the picture it was pasted as.
    #[test]
    fn a_pasted_picture_is_placed_as_a_photo_from_the_window() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let n = h.state().ed.doc.shapes.len();
        let (w, ht) = (120usize, 80usize);
        let pixels = (0..w * ht)
            .map(|i| {
                let v = if i % w < w / 2 { 25 } else { 230 };
                Color32::from_rgb(v, v, v)
            })
            .collect();
        h.state_mut().open_pasted_image(&egui::ColorImage::new([w, ht], pixels));
        wait_for_trace(&mut h);
        {
            let t = h.state().trace.as_ref().unwrap();
            assert!(matches!(t.target, Target::Place));
            assert!((t.aspect - 80.0 / 120.0).abs() < 1e-9, "{}", t.aspect);
        }
        h.get_by_label("Photo").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        h.get_by_label("Place").click();
        h.run_steps(3);
        let s = h.state();
        assert!(s.trace.is_none());
        assert_eq!(s.ed.doc.shapes.len(), n + 1);
        let photo = s.ed.doc.shapes.last().unwrap().photo.as_ref().expect("a photo, with its picture");
        assert!(photo.source.starts_with("data:image/png;base64,"));
        // (The picture as pasted: dark on the left.)
        let design = s.ed.doc.plan();
        let pts: Vec<_> = design.shape_stitches(n).into_iter().flatten().collect();
        let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
        let mid = (lo + hi) / 2.0;
        let left = pts.iter().filter(|p| p.x < mid).count();
        assert!(left * 10 > pts.len() * 6, "{left} of {}", pts.len());
    }

    /// A label too long for its column (in Portuguese, "Ignorar
    /// manchinhas") pushed itself and every row after it left, over the
    /// picture. In each language the rows start where they do in English.
    #[test]
    fn the_options_keep_clear_of_the_picture_in_every_language() {
        use zigzag::i18n;
        let dir = std::env::temp_dir().join(format!("tl-trace-fits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = photo_png(&dir);
        static FONTS: std::sync::OnceLock<std::sync::Arc<egui_system_font_provider::SystemFontProvider>> =
            std::sync::OnceLock::new();
        // How far right of the window's Shapes | Photo choice its last
        // line starts, with every row there is above it.
        let starts = |code: Option<&str>, mode: Mode| -> f32 {
            i18n::set_thread_language(None);
            let mut h = Harness::builder()
                .with_size(Vec2::new(1400.0, 1000.0))
                .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
            i18n::set_thread_language(code);
            crate::theme::install_look(&h.ctx);
            h.ctx.add_font_provider(
                FONTS
                    .get_or_init(|| std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()))
                    .clone(),
            );
            h.ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
            open(&mut h, &png, Target::Open);
            h.run_steps(2);
            let t = h.state_mut().trace.as_mut().unwrap();
            t.mode = mode;
            t.opts.lines = true;
            t.flash.remove_background = true;
            h.run_steps(4);
            let last = match mode {
                Mode::Shapes => tr("Flat logos trace best: a few solid colors, crisp edges. Photos are posterized."),
                Mode::Photo => tr("One thread in rows across the photo: wide where it's dark, a single line where it's light. Resize it or change these in the Stitch panel, and it's sewn again."),
            };
            // (The choice's first: the status bar has a Shapes of its own,
            // lower down.)
            let choice = h
                .query_all_by_label(tr("Shapes"))
                .map(|n| n.rect())
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .expect("the window's Shapes");
            let at = h.get_by_label(last).rect().left() - choice.left();
            i18n::set_thread_language(None);
            at
        };
        for mode in [Mode::Shapes, Mode::Photo] {
            let english = starts(None, mode);
            for l in i18n::LANGUAGES {
                let at = starts(Some(l.code), mode);
                // (A point or two isn't seen.)
                assert!(
                    (at - english).abs() < 2.5,
                    "{} ({}), {mode:?}: its rows start {:.0} points left of where they should",
                    l.name,
                    l.code,
                    english - at
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_trace_shows_the_picture_and_that_its_being_traced() {
        // (It was bare cloth, with a spinner in the theme's text color:
        // white on white in dark mode.)
        fn texts(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) if t.fallback_color == Color32::WHITE => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let pill = |h: &Harness<'_, Studio>, what: &str| {
            let mut all = vec![];
            h.output().shapes.iter().for_each(|s| texts(&s.shape, &mut all));
            all.iter().any(|t| t == what)
        };
        let draws = |h: &Harness<'_, Studio>, id: egui::TextureId| {
            h.output().shapes.iter().any(|s| s.shape.texture_id() == id)
        };
        let dir = std::env::temp_dir().join(format!("tl-trace-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = logo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        open(&mut h, &png, Target::Open);
        wait_for_trace(&mut h);
        h.run_steps(1);
        let original = h.state().trace.as_ref().unwrap().original.as_ref().unwrap().id();
        assert!(!pill(&h, "Tracing…") && !draws(&h, original), "traced: just the trace");

        // A trace that doesn't end, as the first is: nothing made yet.
        let (_tx, rx) = channel();
        let now = h.ctx.input(|i| i.time);
        let t = h.state_mut().trace.as_mut().unwrap();
        let made = (t.preview.take(), t.result.take());
        t.running = Some((t.asked, rx));
        t.started = now;
        h.run_steps(1);
        assert!(pill(&h, "Tracing…") && draws(&h, original), "at once, over the picture");

        // With the last trace to show, that stays, and it's said only
        // once it has taken a moment.
        let t = h.state_mut().trace.as_mut().unwrap();
        (t.preview, t.result) = made;
        t.started = now + 1000.0;
        h.run_steps(1);
        assert!(!pill(&h, "Tracing…") && !draws(&h, original), "a quick one just appears");
        h.state_mut().trace.as_mut().unwrap().started = now - SAY_AFTER;
        h.run_steps(1);
        assert!(pill(&h, "Tracing…") && !draws(&h, original), "a slow one says so");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_keeps_its_size_while_its_restitched() {
        // (The spinner over the picture took the rows under it up with it:
        // every change, the window was shorter until the stitches came.
        // Dragging the angle's bar, it shook.)
        let dir = std::env::temp_dir().join(format!("tl-trace-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = photo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        open(&mut h, &png, Target::Open);
        wait_for_trace(&mut h);
        let size = |h: &Harness<'_, Studio>| {
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("trace-image-window")))
                .unwrap()
                .size()
        };
        for mode in [Mode::Photo, Mode::Shapes] {
            h.state_mut().trace.as_mut().unwrap().mode = mode;
            h.run_steps(2);
            wait_for_trace(&mut h);
            h.run_steps(2);
            let settled = size(&h);
            for k in 1..=3 {
                let t = h.state_mut().trace.as_mut().unwrap();
                t.flash.angle = 20.0 * f64::from(k);
                t.opts.detail = 20.0 * f64::from(k);
                let mut busy = 0;
                for _ in 0..600 {
                    h.run_steps(1);
                    if !h.state().trace_busy() {
                        break;
                    }
                    busy += 1;
                    assert_eq!(size(&h), settled, "{mode:?}, while it's working");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                assert!(busy > 0, "it never worked");
                h.run_steps(2);
                assert_eq!(size(&h), settled, "{mode:?}, once it's done");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_photo_opens_as_an_object_thats_sewn_anew_from_its_settings() {
        let dir = std::env::temp_dir().join(format!("tl-trace-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = photo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.state_mut().ed.doc.settings.hoop = (130.0, 180.0);
        open(&mut h, &png, Target::Open);
        wait_for_trace(&mut h);
        // As big as suits the hoop in front.
        assert_eq!(h.state().trace.as_ref().unwrap().opts.width_mm, 104.0);
        // It opens as shapes, as ever: Photo is a choice.
        assert_eq!(h.state().trace.as_ref().unwrap().mode, Mode::Shapes);
        h.get_by_label("Photo").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        assert_eq!(t.mode, Mode::Photo);
        let Some(Ok(Made::Photo(p))) = &t.result else {
            panic!("not stitched as a photo");
        };
        let (stitches, width) = (p.stitches, p.width_mm);
        assert!(stitches > 1000, "{stitches}");
        assert_eq!(width, t.opts.width_mm, "as wide as the window says");
        // Rows further apart are fewer stitches.
        h.state_mut().trace.as_mut().unwrap().flash.spacing_mm = 3.2;
        h.run_steps(2);
        wait_for_trace(&mut h);
        let Some(Ok(Made::Photo(p))) = &h.state().trace.as_ref().unwrap().result else {
            panic!("not stitched as a photo");
        };
        let fewer = p.stitches;
        assert!(fewer < stitches * 3 / 4, "{fewer} of {stitches}");
        // Without its background, fewer still: what of its shading is like
        // its edges isn't sewn.
        h.get_by_label("Remove background").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        assert!(h.query_by_label("Tolerance").is_some());
        let Some(Ok(Made::Photo(p))) = &h.state().trace.as_ref().unwrap().result else {
            panic!("not stitched as a photo");
        };
        assert!(p.stitches < fewer * 3 / 4, "{} of {fewer}", p.stitches);
        h.get_by_label("Remove background").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        h.get_by_label("Open").click();
        h.run_steps(3);
        assert!(h.state().trace.is_none());
        assert_eq!(h.state().ed.doc.name, "portrait");
        assert_eq!(h.state().ed.doc.settings.hoop, (130.0, 180.0), "in the hoop it was sized for");
        // One object: the photo's frame, as big as the window said, with
        // its picture and the settings it was given there.
        {
            use zigzag::params::Kind;
            let doc = &h.state().ed.doc;
            assert_eq!(doc.shapes.len(), 1);
            let s = &doc.shapes[0];
            assert_eq!(s.params.kind, Some(Kind::Photo));
            assert_eq!((s.params.spacing, s.params.no_background), (Some(3.2), Some(false)));
            let b = zigzag::svg::shapes_bounds(&doc.shapes);
            assert!((b.width() - 1040.0).abs() < 0.5 && (b.height() - 780.0).abs() < 0.5, "{b:?}");
            assert!(b.center().len() < 0.5, "in the middle of the hoop: {b:?}");
            // The picture is the file, kept in the design: saved with it.
            let file = std::fs::read(&png).unwrap();
            assert_eq!(&*s.photo.as_ref().unwrap().source, &*embedded(&file, &Image::decode(&file).unwrap()));
            assert!(doc.to_svg().unwrap().contains("data:image/png;base64,"));
        }
        // Sewn as the window showed it: one thread, no trims.
        h.state_mut().plan_now();
        let d = h.state().ed.design.clone();
        assert_eq!((d.blocks.len(), d.trim_count()), (1, 0));
        assert!(d.stitch_count().abs_diff(fewer) < 20, "{} for {fewer}", d.stitch_count());
        // Selected, its settings are the Stitch panel's: the window's rows.
        h.state_mut().set_selection(&[0]);
        h.run_steps(3);
        // (A row's label, and what it names.)
        let shown = |h: &Harness<'_, Studio>, row: &str| h.query_all_by_label(row).next().is_some();
        for row in ["Angle", "Spacing", "Contrast", "Fabric", "Remove background"] {
            assert!(shown(&h, row), "{row}");
        }
        assert!(!shown(&h, "Tolerance"));
        // Set there, it's sewn anew: without its background, in fewer
        // stitches; for dark cloth, in the light thread.
        h.get_by_label("Remove background").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[0].params.no_background, Some(true));
        assert!(shown(&h, "Tolerance"));
        h.state_mut().plan_now();
        let bare = h.state().ed.design.stitch_count();
        assert!(bare < fewer * 3 / 4, "{bare} of {fewer}");
        let dark = h.state().ed.doc.shapes[0].color;
        h.get_by_label("Dark").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[0].params.dark, Some(true));
        assert_eq!(h.state().ed.doc.shapes[0].color, LIGHT_THREAD);
        h.get_by_label("Light").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[0].color, dark);
        // Made bigger, more rows: not the same stitches further apart.
        h.state_mut().ed.doc.transform(&[0], zigzag::geom::scale_about(zigzag::geom::P::new(0., 0.), 1.5, 1.5)).unwrap();
        h.state_mut().ed.dirty = true;
        h.state_mut().plan_now();
        let bigger = h.state().ed.design.stitch_count();
        assert!(bigger > bare * 2, "{bigger} from {bare}");
        // Placed in that design, it's a second photo, selected.
        // (The first, selected, has a Photo tile in the Stitch panel too.)
        open(&mut h, &png, Target::Place);
        wait_for_trace(&mut h);
        h.state_mut().trace.as_mut().unwrap().mode = Mode::Photo;
        h.run_steps(2);
        wait_for_trace(&mut h);
        h.get_by_label("Place").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
        assert_eq!(h.state().sel_indices().len(), 1);
        assert!(h.state().ed.doc.shapes.iter().all(|s| s.photo.is_some()));
        // (Undone, it's gone, and the first is as it was.)
        h.state_mut().ed.pending_history = Some(crate::app::History::Undo);
        h.run_steps(2);
        assert_eq!(h.state().ed.doc.shapes.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_photos_worth_of_colors_keeps_the_window_on_screen_and_it_can_be_moved() {
        let dir = std::env::temp_dir().join(format!("tl-trace-wide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = logo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        open(&mut h, &png, Target::Open);
        wait_for_trace(&mut h);
        let window = |h: &Harness<'_, Studio>| {
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("trace-image-window")))
                .unwrap()
        };
        let few = window(&h);
        // A photo: a hundred and one colors, and a long thing to say.
        if let Some(Ok(Made::Shapes(r))) = h.state_mut().trace.as_mut().unwrap().result.as_mut() {
            r.colors = (0..101).map(|k| [k as u8, 100, 200]).collect();
        }
        h.run_steps(3);
        let many = window(&h);
        assert!((many.width() - few.width()).abs() < 1.0, "{few:?} {many:?}");
        assert!(many.left() >= 0.0 && many.right() <= 1400.0, "{many:?}");
        assert!(h.query_by_label_contains("+").is_some(), "the rest are counted");
        assert_eq!(swatches_shown(5), (5, 0));
        let (shown, more) = swatches_shown(101);
        assert!(shown < 101 && shown + more == 101);
        // Dragged by its title, it goes where it's put.
        let title = egui::pos2(many.center().x, many.top() + 12.0);
        h.hover_at(title);
        h.run_steps(1);
        h.drag_at(title);
        h.run_steps(1);
        h.hover_at(title + Vec2::new(-200.0, 150.0));
        h.run_steps(1);
        h.drop_at(title + Vec2::new(-200.0, 150.0));
        h.run_steps(2);
        let moved = window(&h);
        assert!((moved.left() - (many.left() - 200.0)).abs() < 2.0, "{many:?} {moved:?}");
        assert!((moved.top() - (many.top() + 150.0)).abs() < 2.0, "{many:?} {moved:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_threads_start_as_the_chart_chosen_in_settings() {
        let dir = std::env::temp_dir().join(format!("tl-trace-chart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = logo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        let source = |h: &Harness<'_, Studio>| h.state().trace.as_ref().unwrap().threads;
        // None chosen: the picture's own colours.
        h.state_mut().set_my_charts(Vec::new());
        open(&mut h, &png, Target::Open);
        assert_eq!(source(&h), None);
        h.state_mut().trace = None;
        // My Charts: the chart in use.
        let isacord = crate::threads::Brand::shown()
            .into_iter()
            .find(|b| b.chart_name().starts_with("Isacord"))
            .unwrap();
        h.state_mut().set_my_charts(vec![isacord]);
        open(&mut h, &png, Target::Open);
        assert_eq!(source(&h), Some(crate::palettes::Source::Chart(isacord)));
        wait_for_trace(&mut h);
        let chart: Vec<[u8; 3]> = crate::threads::chart(isacord).into_iter().map(|c| c.0).collect();
        assert!(traced(&h).colors.iter().all(|c| chart.contains(c)));
        h.state_mut().set_my_charts(Vec::new());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_a_png_traces_it_into_a_design() {
        let dir = std::env::temp_dir().join(format!("tl-trace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = logo_png(&dir);
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        open(&mut h, &png, Target::Open);
        wait_for_trace(&mut h);
        let r = traced(&h);
        assert_eq!(r.colors.len(), 2);
        // What sewing it comes to, once planned: one thread change.
        for _ in 0..300 {
            h.run_steps(1);
            if h.state().trace.as_ref().unwrap().counts.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        h.run_steps(2);
        assert!(h.query_by_label_contains("1 thread change").is_some(), "the summary line");
        // Off, the tracer's own order: traced again.
        h.get_by_label("Order for sewing").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        assert!(!h.state().trace.as_ref().unwrap().opts.sewing_order);
        h.get_by_label("Order for sewing").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        // Snap to the Brother threads, then open it.
        h.state_mut().trace.as_mut().unwrap().threads =
            Some(crate::palettes::Source::Chart(crate::threads::Brand::Brother));
        h.run_steps(2);
        wait_for_trace(&mut h);
        let r = traced(&h);
        let brother: Vec<[u8; 3]> = crate::threads::chart(crate::threads::Brand::Brother)
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert!(
            r.colors.iter().all(|c| brother.contains(c)),
            "{:?}",
            r.colors
        );
        h.get_by_label("Open").click();
        h.run_steps(3);
        assert!(h.state().trace.is_none());
        assert_eq!(h.state().ed.doc.shapes.len(), 2);
        assert_eq!(h.state().ed.doc.name, "logo");
        // Placing it again adds two more, selected.
        open(&mut h, &png, Target::Place);
        wait_for_trace(&mut h);
        h.get_by_label("Place").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes.len(), 4);
        assert_eq!(h.state().sel_indices().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
