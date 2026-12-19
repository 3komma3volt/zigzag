//! The Trace Image window: open, drop or place a PNG/JPEG logo and it is
//! traced into stitchable shapes (VectorCraft's Image Trace), with a live
//! preview while you choose colours, size and how lines are sewn. A photo
//! can be sewn as a photo instead ([`zigzag::photo`]): its light and dark
//! in rows of one thread. It comes into the design as a photo object,
//! its picture with it, to be resized and set otherwise there.

mod controls;
mod foreground;
mod lines;
mod models;
mod saved;
use controls::slider;
use saved::Foreground;
use crate::app::Studio;
use crate::theme::{self, space};
use eframe::egui::{self, Color32, Key, Vec2};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::mpsc::{Receiver, channel};
use zigzag::photo::{FlashOptions, LIGHT_THREAD, Photo};
use zigzag::trace::{Image, ImageEdits, LineDrawing, LineFinder, MaskOptions, SketchCache, TraceOptions, Traced};
use zigzag::{i18n::tr, tr, trn};

/// Open the trace as a new design, or place it in this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Open,
    Place,
}

/// What the image is made into: shapes to stitch, or a photo's stitches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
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
    fn is_empty(&self) -> bool {
        match self {
            Made::Shapes(t) => t.shapes == 0 && t.lines == 0,
            Made::Photo(p) => p.stitches == 0,
        }
    }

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
    edits: ImageEdits,
    isolate: bool,
    cleanup: Option<MaskOptions>,
    finder: Option<LineFinder>,
    drawing: Option<LineDrawing>,
}

impl Want {
    fn same_blurs(&self, other: &Self) -> bool {
        let radii = |f: LineFinder| (f.method, f.blur, f.ratio);
        self.edits == other.edits
            && self.isolate == other.isolate
            && self.cleanup == other.cleanup
            && self.finder.map(radii) == other.finder.map(radii)
    }
}

/// What came of looking for the subject.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// It's cut out of its background.
    Subject,
    /// There's none to tell from its background: the picture is whole.
    Nothing,
    /// It couldn't be looked for: the picture is whole.
    Failed,
}

struct Prepared {
    image: Arc<Image>,
    thumbnail: Option<egui::TextureHandle>,
    picture: OnceLock<zigzag::photo::Picture>,
    /// `None` when the subject wasn't asked for.
    cut: Option<Cut>,
}

impl Prepared {
    fn new(
        original: Arc<Image>,
        edits: ImageEdits,
        mask: Option<&Result<Option<Vec<u8>>, String>>,
        cleanup: Option<MaskOptions>,
        finder: Option<(LineFinder, &SketchCache)>,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        let picture = OnceLock::new();
        let edited = |alpha: Option<&[u8]>| original.edited(edits, alpha).map_err(|e| e.to_string());
        // Without a subject the picture stays whole: an empty one looked
        // as if everything had been taken for background.
        let (mut cut, mut cut_out) = (None, None);
        if let Some(result) = mask {
            cut = Some(Cut::Nothing);
            match result {
                Ok(Some(alpha)) => {
                    let (w, h) = original.size();
                    let cleaned = cleanup.map(|a| zigzag::trace::clean_mask(alpha, w, h, &a));
                    let image = edited(Some(cleaned.as_deref().unwrap_or(alpha)))?;
                    // (The crop may have left the subject out.)
                    if image.rgba().chunks_exact(4).any(|p| p[3] >= 128) {
                        cut = Some(Cut::Subject);
                        cut_out = Some(image);
                    }
                }
                Ok(None) => {}
                Err(_) => cut = Some(Cut::Failed),
            }
        }
        let edited = match cut_out {
            Some(image) => Some(image),
            None if edits == ImageEdits::default() => None,
            None => Some(edited(None)?),
        };
        let image = match finder {
            Some((f, cache)) => cache.render(edited.as_ref().unwrap_or(&original), &f)
                .ok_or_else(|| crate::matte::STOPPED.to_string())?,
            None => match edited {
                Some(image) => image,
                None => return Ok(Self { image: original, thumbnail: None, picture, cut }),
            }
        };
        let texture = ctx.load_texture("trace-edited", thumbnail(&image, PREVIEW), egui::TextureOptions::LINEAR);
        Ok(Self { image: Arc::new(image), thumbnail: Some(texture), picture, cut })
    }

    /// A photo's options, as this picture is sewn: with no subject found,
    /// none of it is background. Where that couldn't be looked for, the
    /// background goes by its color.
    fn photo_options(&self, o: &FlashOptions) -> FlashOptions {
        let mut o = o.clone();
        if self.cut == Some(Cut::Nothing) {
            o.remove_background = false;
        }
        o
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Result,
    Original,
    Edited,
}

type Preview = Result<(Made, egui::ColorImage), String>;
type Done = (u64, Preview, Option<Prepared>);

/// The Line Drawing's threshold to start with: halfway.
const THRESHOLD: f64 = 128.;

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
    editing: Option<(String, u64)>,
    /// The file as it was read: what a photo keeps in its design.
    bytes: Option<Arc<Vec<u8>>>,
    original_uri: Arc<OnceLock<Arc<str>>>,
    image: Arc<Image>,
    // The model sees the original once. Changing the crop or colors only
    // invalidates the edited pixels and their photo sampling.
    mask: Arc<Foreground>,
    models: models::Models,
    cleanup: Option<MaskOptions>,
    /// Follow the checkbox until the user opens or closes the details explicitly.
    background_open: Option<bool>,
    adjustments_open: bool,
    line_settings: lines::Settings,
    prepared: Arc<OnceLock<Result<Prepared, String>>>,
    blurs: Arc<SketchCache>,
    // If a cutout couldn't be sewn, use the same unmasked edits for the
    // preview and placement. Keep the mask cached for the next settings.
    whole: Option<Prepared>,
    /// The Edited view's picture as last shown: kept while new edits are
    /// prepared, so the uncropped original doesn't flash in meanwhile.
    edited_shown: Option<egui::TextureHandle>,
    edits: ImageEdits,
    /// Whether the background can go by its color, in Shapes (white) and
    /// in Photo (plain). Otherwise the subject is looked for.
    plain: (bool, bool),
    drawing: bool,
    satin: bool,
    satin_mm: f64,
    threshold: f64,
    /// While choosing a crop, the preview to restore on cancel.
    before_crop: Option<(View, controls::PreviewZoom)>,
    /// The crop box while it's being chosen (left, top, right and bottom,
    /// as parts of the picture) and what's dragging it.
    crop_box: [f32; 4],
    crop_drag: Option<controls::CropDrag>,
    /// Where the picture being cropped is drawn.
    crop_img: egui::Rect,
    view: View,
    zoom: controls::PreviewZoom,
    initial_width: f64,
    initial_threads: Option<crate::palettes::Source>,
    initial_dark: bool,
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

// Pick backgrounds only on opening an image or explicitly resetting it.
// Switching modes, cropping and retracing preserve both manual choices.
fn initial_options(image: &Image, width_mm: f64, dark_fabric: bool) -> (TraceOptions, FlashOptions) {
    let opts = TraceOptions {
        width_mm,
        remove_background: image.has_white_background(),
        ..TraceOptions::default()
    };
    let flash = FlashOptions {
        dark_fabric,
        remove_background: zigzag::photo::suggest_remove_background(image),
        ..FlashOptions::default()
    };
    (opts, flash)
}

impl TraceUi {
    fn source(&self) -> Option<&Prepared> {
        self.whole.as_ref().or_else(|| self.prepared.get()?.as_ref().ok())
    }

    /// What the Edited view shows: the edited picture, or the original
    /// when there's nothing edited (or it couldn't be). While new edits
    /// are being prepared it's the last one shown.
    fn edited_texture(&mut self) -> Option<&egui::TextureHandle> {
        let preparing = self.whole.is_none() && self.prepared.get().is_none();
        if !preparing {
            self.edited_shown = self.source().and_then(|s| s.thumbnail.clone());
        }
        self.edited_shown.as_ref().or(self.original.as_ref())
    }

    fn remove_background(&self) -> bool {
        match self.mode {
            Mode::Shapes => self.opts.remove_background,
            Mode::Photo => self.flash.remove_background,
        }
    }

    /// A plain background can go by color unless a model was explicitly chosen.
    fn needs_mask(&self) -> bool {
        self.models.explicit_model().is_some() || match self.mode {
            Mode::Shapes => !self.plain.0,
            Mode::Photo => !self.plain.1,
        }
    }

    fn finds_subject(&self) -> bool {
        self.remove_background() && self.needs_mask()
    }

    fn want(&self) -> Want {
        let mut flash = self.flash.clone();
        flash.width_mm = self.opts.width_mm;
        if flash.dark_fabric {
            flash.thread = LIGHT_THREAD;
        }
        let mut opts = self.opts.clone();
        let isolate = self.finds_subject();
        if isolate {
            opts.remove_background = false;
        }
        let finder = if self.mode == Mode::Shapes && self.drawing {
            self.line_settings.finder(opts.detail)
        } else { None };
        Want {
            mode: self.mode,
            finder,
            cleanup: if isolate { self.cleanup } else { None },
            edits: self.edits,
            isolate,
            drawing: (self.mode == Mode::Shapes && self.drawing).then_some(LineDrawing {
                threshold: if finder.is_some() { 128 } else { self.threshold as u8 },
                satin_mm: self.satin.then_some(self.satin_mm),
            }),
            opts,
            threads: self.threads,
            flash,
        }
    }
}

// Bound the raster cost independently of window size. Resizing never
// reruns segmentation, tracing or the stitch planner.
const PREVIEW: Vec2 = Vec2::new(768.0, 640.0);
const OPTIONS_WIDTH: f32 = 312.0;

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
fn swatches_shown(n: usize, width: f32) -> (usize, usize) {
    let each = theme::LIST_SWATCH + space::XS;
    let fit = (width / each).floor() as usize;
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
            png = image.png();
            ("png", png.as_slice())
        }
    };
    format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(data)).into()
}

/// The Photo side's options: `width_mm` wide (the shapes' width too),
/// `aspect` times as tall.
/// `by_color`: its background goes by its color, so how close counts.
fn photo_options(ui: &mut egui::Ui, width_mm: &mut f64, fl: &mut FlashOptions, aspect: f64, by_color: bool, editing: bool) {
    theme::form(ui, "photo-form", |f| {
        if !editing {
            controls::dimensions(f, width_mm, aspect);
        }
        slider(f, tr("Angle"), &mut fl.angle, FlashOptions::default().angle, -90.0..=90.0, "°");
        f.row(tr("Spacing"), |ui, l| {
            ui.add(crate::units::drag_mm(&mut fl.spacing_mm, zigzag::photo::SPACING_MM, 0.05))
                .labelled_by(l);
        });
        slider(f, tr("Contrast"), &mut fl.contrast, FlashOptions::default().contrast, -100.0..=100.0, "%");
        f.row(tr("Fabric"), |ui, _| {
            theme::segmented(
                ui,
                "photo-fabric",
                &mut fl.dark_fabric,
                &[(false, tr("Light")), (true, tr("Dark"))],
            );
        });
        if fl.remove_background && by_color {
            let mut percent = fl.background_tolerance * 100.;
            slider(f, tr("Tolerance"), &mut percent, FlashOptions::default().background_tolerance * 100., 0.0..=100., "%");
            fl.background_tolerance = percent / 100.;
        }
    });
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
        let (opts, flash) = initial_options(
            &image,
            image.width_for(self.hoop_dims()),
            is_dark(self.ed.doc.settings.cloth),
        );
        // A plain logo opens with color removal, even if the previous
        // picture needed a model. Never start inference on file open.
        let saved = self.prefs.matte_model.as_deref().filter(|_| !opts.remove_background && !flash.remove_background);
        let models = models::Models::new(saved);
        self.trace = Some(TraceUi {
            path: path.to_path_buf(),
            editing: None,
            name,
            target,
            bytes: Some(Arc::new(bytes)),
            original_uri: Arc::default(),
            image: Arc::new(image),
            mask: Arc::default(),
            cleanup: models.choice.map(|_| MaskOptions::default()),
            background_open: None,
            adjustments_open: false,
            models,
            line_settings: Default::default(),
            prepared: Arc::default(),
            blurs: Arc::default(),
            whole: None,
            edited_shown: None,
            edits: ImageEdits::default(),
            plain: (opts.remove_background, flash.remove_background),
            drawing: false,
            satin: false,
            satin_mm: 1.5,
            threshold: THRESHOLD,
            before_crop: None,
            crop_box: controls::WHOLE,
            crop_drag: None,
            crop_img: egui::Rect::NOTHING,
            view: View::Result,
            zoom: Default::default(),
            initial_width: opts.width_mm,
            initial_threads: threads,
            initial_dark: flash.dark_fabric,
            mode: Mode::Shapes,
            opts,
            flash,
            threads,
            aspect,
            result: None,
            preview: None,
            original: None,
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
        t.models.poll(ctx);
        if !t.finds_subject() && t.models.active().is_some()
            && (t.models.downloading() || (t.running.is_some()
                && t.traced.as_ref().is_some_and(|w| w.isolate) && t.mask.missing()))
        {
            // Don't make a user wait for a model after unchecking removal.
            t.models.cancel(&mut t.mask);
            t.running = None;
            t.traced = None;
        }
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
        let want = t.want();
        if let Some((n, rx)) = &t.running {
            if t.traced.as_ref().is_some_and(|old| old.finder.is_some() && !old.same_blurs(&want)) {
                t.blurs.cancel();
            }
            match rx.try_recv() {
                Ok((n, done, whole)) => {
                    t.whole = whole;
                    if t.original_uri.get().is_some() {
                        // Only the shared data URI is needed once the source is encoded.
                        t.bytes = None;
                    }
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
                Err(_) if t.blurs.cancelled() => {
                    t.running = None;
                }
                Err(_) => {
                    t.running = None;
                    t.result = Some(Err(tr("couldn't draw the preview").to_owned()));
                    t.preview = None;
                }
            }
        }
        // Settings may have returned to the old value before cancellation
        // completed. A cancelled cache still needs a fresh request.
        if t.blurs.cancelled() {
            t.traced = None;
        }
        // Await an explicit first download. A previous trace must never
        // become placeable while the newly chosen model is unavailable.
        if want.isolate && t.models.pending() && t.mask.missing() {
            return;
        }
        if t.traced.as_ref() == Some(&want) {
            return;
        }
        let threads = match want.threads {
            Some(source) if want.mode == Mode::Shapes => self.trace_threads(source),
            _ => want.opts.threads.clone(),
        };
        let settings = self.ed.doc.settings.clone();
        let Some(t) = self.trace.as_mut() else {
            return;
        };
        let new_blurs = t.traced.as_ref().is_none_or(|old| !old.same_blurs(&want));
        if new_blurs {
            t.blurs.cancel();
            t.blurs = Arc::default();
        }
        if new_blurs || t.traced.as_ref().is_some_and(|old| old.finder != want.finder) {
            t.prepared = Arc::default();
            if !want.isolate && t.mask.raw.get().is_some_and(Result::is_err) {
                t.mask = Arc::default();
            }
        }
        t.whole = None;
        t.traced = Some(want.clone());
        t.asked += 1;
        let n = t.asked;
        let mut opts = want.opts;
        opts.threads = threads;
        let image = t.image.clone();
        let prepared = t.prepared.clone();
        let blurs = t.blurs.clone();
        let mask = t.mask.clone();
        let original_uri = t.original_uri.clone();
        let bytes = t.bytes.clone();
        let model = t.models.active();
        let stop = t.models.stop.clone();
        let (tx, rx) = channel();
        let (count_tx, count_rx) = channel();
        t.counting = (want.mode == Mode::Shapes).then_some(count_rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            // Resolve a saved mask before considering model inference. Cache
            // an encoded copy of each new mask before enabling Apply.
            let prepare = || -> anyhow::Result<()> {
                if want.isolate && mask.missing() {
                    let _ = mask.raw.get_or_init(|| {
                        models::mask(&image, model, &stop).map_err(|e| format!("{e:#}"))
                    });
                }
                if !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    mask.prepare(image.size())?;
                    if let Some(bytes) = bytes {
                        original_uri.get_or_init(|| embedded(&bytes, &image));
                    }
                }
                Ok(())
            };
            if let Err(e) = prepare() {
                let _ = tx.send((n, Err(format!("{e:#}")), None));
                repaint.request_repaint();
                return;
            }
            let source = prepared.get_or_init(|| {
                let raw = mask.raw.get().filter(|_| want.isolate);
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(crate::matte::STOPPED.into());
                }
                Prepared::new(image.clone(), want.edits, raw, want.cleanup,
                    want.finder.map(|f| (f, blurs.as_ref())), &repaint)
            });
            if stop.load(std::sync::atomic::Ordering::Relaxed) || blurs.cancelled() {
                return;
            }
            let render = |src: &Prepared, opts: &TraceOptions| match want.mode {
                Mode::Shapes => match want.drawing {
                    Some(drawing) => zigzag::trace::trace_lines(&src.image, opts, drawing),
                    None => zigzag::trace::trace(&src.image, opts),
                }
                    .map(Made::Shapes)
                    .map_err(|e| format!("{e:#}"))
                    .and_then(|m| {
                        let img = rasterize(m.svg(), PREVIEW).ok_or(tr("couldn't draw the preview"))?;
                        Ok((m, img))
                    }),
                Mode::Photo => {
                    let pic = src.picture.get_or_init(|| zigzag::photo::Picture::of(&src.image));
                    zigzag::photo::flash_preview(pic, &src.photo_options(&want.flash))
                        .map_err(|e| format!("{e:#}"))
                        .and_then(|(p, runs)| {
                            let img = rasterize_photo(&runs, p.width_mm, p.height_mm, p.thread, PREVIEW)
                                .ok_or(tr("couldn't draw the preview"))?;
                            Ok((Made::Photo(p), img))
                        })
                }
            };
            let usable = |result: &Preview| result.as_ref().is_ok_and(|(made, _)| !made.is_empty());
            let mut r = source.as_ref().map_err(Clone::clone).and_then(|src| render(src, &opts));
            let mut whole = None;
            // A nonempty mask can still vanish when small pieces are filtered
            // or photo rows miss it. Retry once without removal. Only replace
            // the result if the same edits actually give us something to sew.
            let removing = match want.mode {
                Mode::Shapes => want.isolate || (opts.remove_background && want.drawing.is_none()),
                Mode::Photo => want.flash.remove_background,
            };
            // A retry without the mask has different pixels.
            let uncut_blurs = SketchCache::default();
            if removing && !usable(&r) && !blurs.cancelled()
                && let Ok(mut uncut) = Prepared::new(image, want.edits, None, None,
                    want.finder.map(|f| (f, &uncut_blurs)), &repaint)
            {
                uncut.cut = Some(Cut::Nothing);
                opts.remove_background = false;
                let retry = render(&uncut, &opts);
                if usable(&retry) {
                    whole = Some(uncut);
                    r = retry;
                }
            }
            // The shapes' plan, for what sewing them comes to, after the
            // picture's shown (sent on: a later request may be waiting).
            let svg = match &r {
                Ok((Made::Shapes(t), _)) => Some(t.svg.clone()),
                _ => None,
            };
            if tx.send((n, r, whole)).is_err() {
                // The window was closed during tracing. No counts are needed.
                return;
            }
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
        let previous_model = t.models.choice;
        let busy = t.running.is_some();
        // Enter applies a crop before it can open a design.
        let cropping = t.cropping();
        egui::Window::new(tr("Trace Image"))
            .id(egui::Id::unique("trace-image-window"))
            .title_frame(crate::theme::title_frame(ctx))
            .open(&mut open)
            .resizable(true)
            .min_size([660., 365.])
            .default_size([880., 540.])
            .max_size((ctx.content_rect().size() - Vec2::new(36., 72.)).max(Vec2::new(660., 365.)))
            .collapsible(false)
            // (Opens under the toolbar, in the middle; then it's wherever
            // it's dragged, kept on screen.)
            .pivot(egui::Align2::CENTER_TOP)
            .default_pos(egui::pos2(ctx.content_rect().center().x, 80.0))
            .show(ctx, |ui| {
                let height = (ui.available_height() - 24. - space::M - 2. * ui.spacing().item_spacing.y).max(260.);
                let width = (ui.available_width() - OPTIONS_WIDTH - space::M).max(320.);
                let preview = Vec2::new(width, height - 110.);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = space::M;
                    // Preview.
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.set_min_height(height);
                        let result = if t.mode == Mode::Photo { tr("Stitched") } else { tr("Traced") };
                        if theme::segmented(ui, "trace-view", &mut t.view, &[
                            (View::Result, result), (View::Edited, tr("Edited")), (View::Original, tr("Original")),
                        ]) {
                            // (The box let go, the zoom kept: in the view
                            // picked, as it was before Crop.)
                            if let Some((_, zoom)) = t.before_crop.take() {
                                t.zoom = zoom;
                            }
                            t.crop_drag = None;
                        }
                        ui.add_space(space::S);
                        let (r, _) = ui.allocate_exact_size(preview, egui::Sense::hover());
                        let p = theme::pal_ui(ui);
                        // On the hat's color (Document › Preview on), as it will sew:
                        // but a photo for dark cloth on dark, for light on light.
                        let cloth = match (t.mode, t.flash.dark_fabric) {
                            (Mode::Photo, dark) if dark != is_dark(cloth) && t.view == View::Result => {
                                if dark { DARK_CLOTH } else { LIGHT_CLOTH }
                            }
                            _ => cloth,
                        };
                        ui.painter().rect_filled(r, 6.0, Color32::from_rgb(cloth[0], cloth[1], cloth[2]));
                        // (Nothing made of it yet: the picture itself, faint, rather
                        // than bare cloth for the seconds a big one takes.)
                        let first = busy && t.view == View::Result && t.preview.is_none();
                        let tex = match t.view {
                            View::Result if !first => t.preview.as_ref(),
                            View::Edited => t.edited_texture(),
                            _ => t.original.as_ref(),
                        };
                        if let Some((id, size)) = tex.map(|tex| (tex.id(), tex.size_vec2())) {
                            let img = t.zoom.image_rect(ui, r, size);
                            // Sample just the visible part, keeping the cloth's
                            // rounded corners when the image fills the frame.
                            let visible = img.intersect(r);
                            let uv = |p: egui::Pos2| ((p - img.min) / img.size()).to_pos2();
                            let part = egui::Rect::from_min_max(uv(visible.min), uv(visible.max));
                            let radius = if img.expand(0.5).contains_rect(r) { 6. } else { 0. };
                            let tint = if first { Color32::from_white_alpha(90) } else { Color32::WHITE };
                            ui.painter_at(r).add(egui::epaint::RectShape::filled(visible, radius, tint).with_texture(id, part));
                            if t.cropping() {
                                t.drag_crop(ui, img);
                            }
                        }
                        let time = ui.input(|i| i.time);
                        if busy && t.view != View::Original && (first || time - t.started >= SAY_AFTER) {
                            // (Painted, not put: put there, the rows under the
                            // picture went up under it, and the window with them.)
                            let doing = if t.finds_subject() && t.mask.missing() { tr("Removing the background…") } else if t.mode == Mode::Photo { tr("Stitching the preview…") } else { tr("Tracing…") };
                            working(ui.painter(), r.center(), doing, time);
                        }
                        t.picture_tools(ui, r);
                        if t.cropping() && !typing && ui.input(|i| i.key_pressed(Key::Enter)) {
                            t.finish_crop();
                        }
                        ui.add_space(space::S);
                        let line = match &t.result {
                            _ if t.cropping() => tr("Drag the box or its handles.").to_string(),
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
                                let mut parts = vec![trn!("{n} color", "{n} colors", n = r.colors.len())];
                                if r.shapes > 0 {
                                    parts.push(trn!("{n} shape", "{n} shapes", n = r.shapes));
                                }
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
                            Some(Err(e)) => tr(e).to_string(),
                            None => tr("Tracing…").into(),
                        };
                        let line = if t.zoom.is_zoomed() && matches!(t.result, Some(Ok(_))) {
                            format!("{} · {line}", tr("Drag to pan"))
                        } else {
                            line
                        };
                        // (No wider than the picture, however much there is to say
                        // or however many colors a photo comes to: cut short,
                        // whole on hover. The window is as wide as its widest
                        // row, and a row of a hundred swatches was off the screen.)
                        ui.allocate_ui(Vec2::new(width, 14.0), |ui| {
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
                                let (shown, more) = swatches_shown(colors.len(), width);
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
                        ui.set_width(OPTIONS_WIDTH);
                        ui.spacing_mut().item_spacing.y = space::S;
                        let top = ui.cursor().top();
                        t.mode_selector(ui);
                        ui.add_space(space::S);
                        let remaining = height - (ui.cursor().top() - top);
                        egui::ScrollArea::vertical().id_salt("trace-controls")
                            .max_height(remaining).auto_shrink([false,true]).show(ui, |ui| {
                                t.controls(ui, &thread_choices);
                            });
                    });
                });
                ui.add_space(space::M);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let accent = theme::pal_ui(ui).accent;
                        let ready = !cropping && !t.cropping() && matches!(t.result, Some(Ok(_)))
                            && t.running.is_none()
                            && t.traced.as_ref() == Some(&t.want());
                        let label = match t.target {
                            Target::Open => tr("Open"),
                            Target::Place if t.editing.is_some() => tr("Apply"),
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
                        if ui.button(tr("Reset to Defaults")).clicked() {
                            t.reset();
                            ok = false;
                        }
                    },
                );
            });
        if t.models.choice != previous_model {
            self.prefs.matte_model = t.models.choice.map(|m| m.id.to_string());
            self.prefs.save();
        }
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
        let (path, target) = (t.path.as_path(), t.target);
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
        self.ws.status = match (self.apply_trace(t, made), target) {
            (Ok(()), Target::Open) => tr!("Traced {what}. Save to keep it as SVG.", what = what),
            (Ok(()), Target::Place) if t.editing.is_some() => what,
            (Ok(()), Target::Place) => tr!("Placed traced {what}.", what = what),
            (Err(e), Target::Open) => tr!("Couldn't open the trace: {error}", error = format!("{e:#}")),
            (Err(e), Target::Place) => tr!("Couldn't place the trace: {error}", error = format!("{e:#}")),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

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

    // A saved mask can come from a version or platform that offers models
    // this Mac cannot run. The mask still overrides white removal.
    #[cfg(target_os = "macos")]
    #[test]
    fn reopening_on_a_mac_keeps_an_explicit_mask_on_white() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let pixels = (0..8000)
            .map(|i| match (i % 100, i / 100) {
                (10..50, 10..70) => Color32::RED,
                (50..90, 10..70) => Color32::BLUE,
                _ => Color32::WHITE,
            })
            .collect();
        h.state_mut().open_pasted_image(&egui::ColorImage::new([100, 80], pixels));
        let t = h.state_mut().trace.as_mut().unwrap();
        assert!(t.plain.0);
        t.choose_model(Some(&crate::matte::U2NETP));
        t.opts.remove_background = true;
        // The embedded mask keeps only the blue rectangle.
        let alpha = (0..8000)
            .map(|i| match (i % 100, i / 100) {
                (50..90, 10..70) => 255,
                _ => 0,
            })
            .collect();
        t.mask.raw.set(Ok(Some(alpha))).unwrap();
        wait_for_trace(&mut h);
        let before = traced(&h);
        assert_eq!(before.shapes, 1);
        h.get_by_label("Place").click();
        h.run_steps(3);
        relink(&mut h);
        let svg = h.state().ed.doc.to_svg().unwrap();
        let doc = zigzag::document::Document::from_svg(&svg, "test", None).unwrap();
        let saved = doc.saved_trace(doc.trace_id(0).unwrap()).unwrap();
        assert!(saved.mask.is_some() && saved.settings.contains("u2netp"));
        h.state_mut().set_document(doc);
        h.state_mut().edit_trace(0);
        wait_for_trace(&mut h);
        let after = traced(&h);
        assert_eq!(after.shapes, before.shapes);
        assert_eq!(after.svg, before.svg);
        let t = h.state_mut().trace.as_mut().unwrap();
        assert!(t.models.active().is_none());
        assert_eq!(t.models.explicit_model(), Some("u2netp"));
        t.reset();
        assert!(t.models.explicit_model().is_none());
    }

    /// A new trace is separate parts: one Undo has it linked to its picture.
    fn relink(h: &mut Harness<'_, Studio>) {
        assert!(h.state().ed.doc.trace_id(0).is_none(), "converted by itself");
        assert!(h.state_mut().apply_history(crate::app::History::Undo));
        assert!(h.state().ed.doc.trace_id(0).is_some());
        h.run_steps(2);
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
        // Measure from the footer edge. The centered mode selector changes
        // width with its translation, but the checkbox column stays put.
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
            let last = h.get_by_label(tr("Remove background")).rect();
            let right = h.get_by_label(tr("Open")).rect().right();
            // The status bar has a Shapes of its own, lower down.
            let choice = h
                .query_all_by_label(tr("Shapes"))
                .map(|n| n.rect())
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .expect("the window's Shapes");
            let tabs = choice.union(h.get_by_label(tr("Line Drawing")).rect());
            assert!((right - tabs.center().x - OPTIONS_WIDTH / 2.).abs() < 1.5,
                "{code:?} {mode:?}: {tabs:?}, panel ends at {right}");
            let at = last.left() - right;
            if mode == Mode::Shapes {
                h.get_by_label(tr("Adjust image")).click();
                h.run_steps(3);
                let header = h.get_by_label(tr("Adjust image")).rect();
                let mut column = None;
                for name in [tr("Hue"), tr("Saturation"), tr("Brightness")] {
                    let bar = h.get_by_role_and_label(egui::accesskit::Role::Slider, name).rect();
                    assert!(bar.top() > header.bottom() && bar.left() > last.left() && bar.right() + 64. <= right,
                        "{code:?}: {bar:?}, panel ends at {right}");
                    assert_eq!(*column.get_or_insert(bar.x_range()), bar.x_range());
                }
            }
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
        // its edges isn't sewn. (It goes by its color where the subject
        // can't be looked for, as here: a test asks no model.)
        h.state_mut().trace.as_mut().unwrap().mask.raw.set(Err("no model".into())).unwrap();
        h.get_by_label("Remove background").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        assert!(h.query_all_by_label("Tolerance").any(|n| n.accesskit_node().value().as_deref() == Some("30%")));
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
        assert_eq!(swatches_shown(5, 380.), (5, 0));
        let (shown, more) = swatches_shown(101, 380.);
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

    #[test]
    fn image_adjustments_fold_in_the_options_and_background_choices_survive_retracing() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .with_pixels_per_point(2.)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        crate::theme::install_look(&h.ctx);
        let mut image = egui::ColorImage::filled([100, 100], Color32::WHITE);
        for y in 25..75 {
            for x in 25..75 {
                image[(x, y)] = Color32::RED;
            }
        }
        h.state_mut().open_pasted_image(&image);
        wait_for_trace(&mut h);
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.opts.remove_background && t.flash.remove_background && !t.finds_subject());
        assert!(h.query_all_by_label("Hue").next().is_none());
        assert_eq!(h.query_by_label("Collapse · Remove background").is_none(), models::AVAILABLE.is_empty());
        let checks = ["Sew thin lines as lines", "Order for sewing",
            "Remove background"].map(|name| h.get_by_label(name).rect());
        let specks = h.get_by_role_and_label(egui::accesskit::Role::Label, "Ignore specks").rect();
        assert!((specks.left() - checks[0].left()).abs() < 1., "{specks:?} {checks:?}");
        for pair in checks.windows(2) {
            assert!((pair[0].left() - pair[1].left()).abs() < 1.);
            assert!((0.0..15.0).contains(&(pair[1].top() - pair[0].bottom())));
        }
        let crop = h.get_by_label("Crop").rect();
        assert!(crop.right() < checks[0].left() && crop.bottom() < checks[0].top());
        h.get_by_label("Remove background").click();
        h.run_steps(3);
        assert_eq!(h.query_by_label("Expand · Remove background").is_none(), models::AVAILABLE.is_empty());
        let header = h.get_by_label("Adjust image").rect();
        assert!(header.top() > specks.bottom() && header.bottom() < checks[0].top());
        assert!((header.left() - checks[0].left()).abs() < 1.);
        let expand = h.get_by_label("Expand · Adjust image");
        assert!((expand.rect().left() - header.right() - space::XS).abs() < 1.);
        expand.click();
        h.run_steps(3);
        // Opening the group leaves the preview and the controls above it in place.
        assert_eq!(crop, h.get_by_label("Crop").rect());
        assert_eq!(header, h.get_by_label("Adjust image").rect());
        assert!(h.query_by_label("Reset").is_none());
        let detail = h.get_by_role_and_label(egui::accesskit::Role::Slider, "Detail").rect();
        let rows = ["Hue", "Saturation", "Brightness"].map(|name| {
            let label = h.get_by_role_and_label(egui::accesskit::Role::Label, name).rect();
            let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, name).rect();
            assert!(label.right() < slider.left() && (slider.left() - detail.left()).abs() < 1.);
            assert!(label.top() > header.bottom() && (slider.center().y - label.center().y).abs() < 1.);
            (label, slider)
        });
        for (label, slider) in &rows[1..] {
            assert!((label.right() - rows[0].0.right()).abs() < 1.);
            assert_eq!(slider.x_range(), rows[0].1.x_range());
        }
        let [(_, hue), (_, saturation), (_, brightness)] = rows;
        assert!((hue.center().y + brightness.center().y - 2. * saturation.center().y).abs() < 1.);
        assert!(brightness.bottom() < h.get_by_label("Sew thin lines as lines").rect().top());
        assert!(h.query_by_label_contains("Reset ·").is_none());
        drag_between(&mut h, hue.center(), hue.right_center() - egui::vec2(10., 0.));
        assert!(h.state().trace.as_ref().unwrap().edits.hue > 90.);
        h.get_by_label("Original").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Hue").next().is_some());
        assert!(h.state().trace.as_ref().unwrap().view == View::Original);
        h.get_by_label("Collapse · Adjust image").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Hue").next().is_none());
        assert!(h.state().trace.as_ref().unwrap().edits.hue > 90.);
        // (Its colors don't show on the original: opened, they're on Edited.)
        h.get_by_label("Adjust image").click();
        h.run_steps(3);
        assert!(h.state().trace.as_ref().unwrap().view == View::Edited);
        // (One choice, for Shapes and Photo.)
        h.get_by_label("Photo").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Hue").next().is_some());
        assert!(!h.state().trace.as_ref().unwrap().flash.remove_background);
        h.get_by_label("Line Drawing").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Hue").next().is_some());
        h.get_by_label("Adjust image").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Hue").next().is_none());
        h.query_all_by_label("Shapes")
            .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
            .expect("the trace mode above the status bar")
            .click();
        h.run_steps(3);
        let t = h.state_mut().trace.as_mut().unwrap();
        t.set_crop(Some([5, 5, 90, 90]));
        t.edits.hue = 45.;
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        assert!(!t.opts.remove_background && !t.flash.remove_background);
        let crop_marked = |h: &Harness<'_, Studio>| {
            let rect = h.get_by_label("Crop").rect();
            let accent = theme::pal(&h.ctx).accent;
            h.output().shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Circle(c) if rect.contains(c.center) && c.fill == accent))
        };
        assert!(crop_marked(&h));
        assert!(h.query_by_label("Reset · Crop").is_none());
        h.get_by_label("Crop").click();
        h.run_steps(3);
        h.get_by_label("Apply crop").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.edits.crop.is_none());
        assert_eq!(t.edits.hue, 45.);
        assert!(!crop_marked(&h));
        h.get_by_label("Reset to Defaults").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert_eq!(t.edits, ImageEdits::default());
        assert!(t.opts.remove_background && t.flash.remove_background && !t.finds_subject());
    }

    #[test]
    fn the_crop_box_is_dragged_by_its_handles_until_done() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([160, 100], Color32::RED));
        wait_for_trace(&mut h);
        h.run_steps(3);
        let crop = |h: &Harness<'_, Studio>| h.state().trace.as_ref().unwrap().edits.crop;
        let boxed = |h: &Harness<'_, Studio>| h.state().trace.as_ref().unwrap().crop_box;
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        let crop_button = h.get_by_label("Crop").rect();
        h.get_by_label("Crop").click();
        h.run_steps(3);
        assert_eq!(h.get_by_label("Apply crop").rect(), crop_button);
        let cancel = h.get_by_label("Cancel crop").rect();
        assert!(cancel.right() < crop_button.left() && cancel.center().y == crop_button.center().y);
        let id = h.state().trace.as_ref().unwrap().original.as_ref().unwrap().id();
        let img = h.output().shapes.iter().find(|s| s.shape.texture_id() == id).unwrap()
            .shape.visual_bounding_rect();
        let drag = |h: &mut Harness<'_, Studio>, from: [f32; 2], to: [f32; 2]| {
            let [from, to] = [from, to].map(|v| img.lerp_inside(Vec2::from(v)));
            drag_between(h, from, to);
        };
        // Round all of it at first, its corner and sides there to drag.
        assert_eq!(boxed(&h), controls::WHOLE);
        drag(&mut h, [0., 0.], [0.2, 0.2]);
        assert!(close(boxed(&h), [0.2, 0.2, 1., 1.]), "{:?}", boxed(&h));
        drag(&mut h, [1., 0.6], [0.7, 0.3]);
        assert!(close(boxed(&h), [0.2, 0.2, 0.7, 1.]), "a side: {:?}", boxed(&h));
        drag(&mut h, [0.4, 1.], [0.4, 0.6]);
        // Moved whole from inside it, kept on the picture.
        drag(&mut h, [0.4, 0.4], [0.5, 0.5]);
        assert!(close(boxed(&h), [0.3, 0.3, 0.8, 0.7]), "{:?}", boxed(&h));
        drag(&mut h, [0.5, 0.5], [0., 0.5]);
        assert!(close(boxed(&h), [0., 0.3, 0.5, 0.7]), "{:?}", boxed(&h));
        // Outside it, a new one; a click changes nothing.
        drag(&mut h, [0.6, 0.1], [0.9, 0.9]);
        assert!(close(boxed(&h), [0.6, 0.1, 0.9, 0.9]), "{:?}", boxed(&h));
        drag(&mut h, [0.2, 0.2], [0.2, 0.2]);
        assert!(close(boxed(&h), [0.6, 0.1, 0.9, 0.9]), "{:?}", boxed(&h));
        assert!(crop(&h).is_none(), "not until applied");
        // A corner over the checkmark is still draggable.
        let corner = h.get_by_label("Apply crop").rect().left_center();
        let v = (corner - img.min) / img.size();
        drag(&mut h, [0.9, 0.1], [v.x, v.y]);
        let b = boxed(&h);
        assert!((b[2] - v.x).abs() < 0.01 && (b[1] - v.y).abs() < 0.01, "{b:?} {v:?}");
        drag(&mut h, [v.x, v.y], [0.9, 0.1]);
        assert!(close(boxed(&h), [0.6, 0.1, 0.9, 0.9]), "{:?}", boxed(&h));
        // Enter applies the crop without opening the design.
        h.key_press(Key::Enter);
        h.run_steps(3);
        let near = |h: &Harness<'_, Studio>, want: [u32; 4]| {
            crop(h).is_some_and(|c| c.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1))
        };
        assert!(near(&h, [96, 10, 144, 90]), "{:?}", crop(&h));
        wait_for_trace(&mut h);
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.view == View::Result, "a changed crop should show the trace");
        let preview = t.preview.as_ref().unwrap().id();
        assert!(h.output().shapes.iter().any(|s| s.shape.texture_id() == preview));
        // Start over from the whole picture without losing the committed crop.
        h.get_by_label("Crop").click();
        h.run_steps(3);
        assert_eq!(boxed(&h), controls::WHOLE);
        // (Left for another view: as it was.)
        drag(&mut h, [0.6, 0.5], [0.1, 0.2]);
        h.get_by_label("Edited").click();
        h.run_steps(2);
        assert!(!h.state().trace.as_ref().unwrap().cropping() && near(&h, [96, 10, 144, 90]));
        // Cancel discards only the new box and restores the previous view.
        h.get_by_label("Zoom In").click();
        h.run_steps(3);
        h.get_by_label("Crop").click();
        h.run_steps(3);
        drag(&mut h, [0.1, 0.2], [0.7, 0.8]);
        h.get_by_label("Cancel crop").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(!t.cropping() && t.view == View::Edited && t.zoom.is_zoomed());
        assert!(near(&h, [96, 10, 144, 90]));
        h.get_by_label("Crop").click();
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(!h.state().trace.as_ref().unwrap().cropping() && near(&h, [96, 10, 144, 90]));
        h.get_by_label("Crop").click();
        h.run_steps(3);
        assert_eq!(boxed(&h), controls::WHOLE);
        assert!(crop(&h).is_some());
        h.get_by_label("Apply crop").click();
        h.run_steps(3);
        assert!(crop(&h).is_none());
        // Another view picked mid-crop keeps the zoom it had.
        h.get_by_label("Zoom In").click();
        h.run_steps(3);
        h.get_by_label("Crop").click();
        h.run_steps(3);
        h.get_by_label("Edited").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(!t.cropping() && t.view == View::Edited && t.zoom.is_zoomed());
    }

    fn drag_between(h: &mut Harness<'_, Studio>, from: egui::Pos2, to: egui::Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        h.hover_at(to);
        h.run_steps(2);
        h.drop_at(to);
        h.run_steps(2);
    }

    #[test]
    fn zoom_and_pan_only_move_the_preview() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([160, 100], Color32::RED));
        wait_for_trace(&mut h);
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        let (asked, width) = (t.asked, t.opts.width_mm);
        let id = t.preview.as_ref().unwrap().id();
        let picture = |h: &Harness<'_, Studio>| {
            let image = h.output().shapes.iter().find(|s| s.shape.texture_id() == id).unwrap();
            let egui::Shape::Rect(r) = &image.shape else { panic!("missing preview") };
            assert!(image.clip_rect.contains_rect(r.rect));
            (image.clip_rect, r.brush.as_ref().unwrap().uv)
        };
        let (frame, fitted) = picture(&h);
        let plus = h.get_by_label("Zoom In").rect();
        let minus = h.get_by_label("Zoom Out").rect();
        assert!(plus.center().distance(frame.right_bottom() - Vec2::splat(25.)) < 1.);
        assert!(minus.right() < plus.left() && minus.center().y == plus.center().y);
        let crop = h.get_by_label("Crop").rect();
        assert!(crop.center().distance(frame.right_top() + egui::vec2(-25., 25.)) < 1.);

        h.get_by_label("Adjust image").click();
        h.run_steps(3);
        assert_eq!(picture(&h), (frame, fitted));
        h.get_by_label("Adjust image").click();
        h.run_steps(3);
        assert_eq!(picture(&h), (frame, fitted));

        for _ in 0..3 {
            h.get_by_label("Zoom In").click();
            h.run_steps(3);
        }
        let (clip, enlarged) = picture(&h);
        assert_eq!(clip, frame);
        assert!((enlarged.width() - 0.5).abs() < 0.001);
        assert!(h.query_by_label_contains("Drag to pan").is_some());
        let delta = egui::vec2(45., -30.);
        drag_between(&mut h, frame.center(), frame.center() + delta);
        let panned = picture(&h).1.center();
        let expected = enlarged.center() - delta * enlarged.size() / frame.size();
        assert!(panned.distance(expected) < 0.001);
        h.get_by_label("Zoom Out").click();
        h.run_steps(3);
        let smaller = picture(&h).1;
        assert!(smaller.width() > enlarged.width() && smaller.width() < fitted.width());
        assert!(smaller.center().distance(panned) < 0.001);
        drag_between(&mut h, frame.center(), frame.right_bottom());
        assert!(picture(&h).1.min.distance(egui::Pos2::ZERO) < 0.001, "stop at the edges");
        h.query_all_by_label("Zoom to Fit")
            .find(|n| frame.contains(n.rect().center())).unwrap().click();
        h.run_steps(3);
        assert_eq!(picture(&h).1, fitted);
        assert!(h.query_by_label_contains("Drag to pan").is_none());
        let t = h.state().trace.as_ref().unwrap();
        assert_eq!((t.asked, t.opts.width_mm, t.edits.crop), (asked, width, None));
    }

    #[test]
    fn resizes_crops_and_resets_without_retracing_on_resize() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([200, 100], Color32::RED));
        wait_for_trace(&mut h);
        h.run_steps(3);
        let window = |h: &Harness<'_, Studio>| {
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("trace-image-window")))
                .unwrap()
        };
        let before = window(&h);
        let start = before.max - Vec2::splat(4.);
        let n = h.state().trace.as_ref().unwrap().asked;
        drag_between(&mut h, start, start + Vec2::new(100., 80.));
        let after = window(&h);
        assert!(
            after.width() > before.width() + 60. && after.height() > before.height() + 50.,
            "{before:?} {after:?}"
        );
        assert_eq!(h.state().trace.as_ref().unwrap().asked, n);
        h.get_by_label("Zoom In").click();
        h.run_steps(3);
        h.get_by_label("Crop").click();
        h.run_steps(3);
        let id = h.state().trace.as_ref().unwrap().original.as_ref().unwrap().id();
        let bounds = h
            .output()
            .shapes
            .iter()
            .find(|s| s.shape.texture_id() == id)
            .unwrap()
            .shape
            .visual_bounding_rect();
        drag_between(&mut h, bounds.right_center(), bounds.center());
        // The crop still needs confirmation.
        assert!(h.state().trace.as_ref().unwrap().edits.crop.is_none());
        h.get_by_label("Apply crop").click();
        h.run_steps(3);
        let t = h.state_mut().trace.as_mut().unwrap();
        assert!((t.aspect - 1.).abs() < 0.03, "{:?}", t.edits.crop);
        assert!(t.view == View::Result);
        t.edits.hue = 120.;
        t.opts.detail = 12.;
        wait_for_trace(&mut h);
        assert_eq!(traced(&h).colors, vec![[0, 255, 0]]);
        let t = h.state_mut().trace.as_mut().unwrap();
        t.edits.saturation = -90.;
        t.edits.brightness = 50.;
        let edits = t.edits;
        h.get_by_label("Adjust image").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert_eq!(t.edits, edits);
        assert_eq!(t.opts.detail, 12.);
        assert!(h.query_by_label("Reset · Detail").is_none());
        h.get_by_label("Reset to Defaults").click();
        h.run_steps(2);
        assert!(h.query_all_by_label("Hue").next().is_none());
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        assert_eq!(t.edits, ImageEdits::default());
        assert_eq!(t.opts.detail, TraceOptions::default().detail);
        assert_eq!(t.aspect, 0.5);
        assert_eq!(traced(&h).colors, vec![[255, 0, 0]]);
    }

    #[test]
    fn an_edited_photo_keeps_the_mask_and_crop_when_reopened() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.mode = Mode::Photo;
        t.mask.raw
            .set(Ok(Some((0..8000).map(|i| if i % 100 < 30 { 0 } else { 255 }).collect())))
            .unwrap();
        t.flash.remove_background = true;
        assert!(t.finds_subject());
        t.edits.hue = 120.;
        t.set_crop(Some([10, 0, 90, 80]));
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        let src = t.prepared.get().unwrap().as_ref().unwrap();
        assert_eq!(src.image.size(), (80, 80));
        let expected = embedded(&[], &src.image);
        assert_eq!(&src.image.rgba()[..4], &[0, 255, 0, 0]);
        assert_eq!(&src.image.rgba()[120..124], &[0, 255, 0, 255]);
        h.get_by_label("Place").click();
        h.run_steps(3);
        let svg = h.state().ed.doc.to_svg().unwrap();
        let doc = zigzag::document::Document::from_svg(&svg, "again", None).unwrap();
        assert_eq!(doc.shapes[0].photo.as_ref().unwrap().source, expected);
        assert_eq!(doc.shapes[0].params.no_background, Some(true));
        assert!(doc.plan().stitch_count() > 0);
        h.state_mut().set_document(doc);
        h.state_mut().edit_trace(0);
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.mask.encoded.get().is_some());
        assert_eq!(t.image.size(), (100, 80));
        assert_eq!(t.edits.crop, Some([10, 0, 90, 80]));
        assert_eq!(t.edits.hue, 120.);
        assert_eq!(t.source().unwrap().image.rgba()[3], 0);
        assert!(t.flash.remove_background);
        let id = t.editing.as_ref().unwrap().0.clone();
        h.state_mut().trace = None;
        h.state_mut().convert_trace(&id);
        let d = &h.state().ed.doc;
        assert!(d.trace_id(0).is_none() && d.shapes[0].photo.is_none());
        assert!(!d.to_svg().unwrap().contains("data:image"));
        assert!(d.stitches_editable(0).is_ok());
        assert!(h.state_mut().apply_history(crate::app::History::Undo));
        assert!(h.state().ed.doc.saved_trace(&id).unwrap().mask.is_some());
    }

    #[test]
    fn a_cutout_too_small_to_sew_keeps_the_edits_and_places_the_whole_photo() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.mode = Mode::Photo;
        t.edits.hue = 120.;
        t.set_crop(Some([10, 0, 90, 80]));
        // A single positive pixel survives the mask check, but not the
        // cleanup when the photo is converted to rows of stitches.
        let mut alpha = vec![0; 8000];
        alpha[4050] = 255;
        t.mask.raw.set(Ok(Some(alpha))).unwrap();
        t.flash.remove_background = true;
        wait_for_trace(&mut h);
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        let src = t.source().unwrap();
        assert_eq!(src.cut, Some(Cut::Nothing));
        assert_eq!(src.image.size(), (80, 80));
        assert_eq!(&src.image.rgba()[..4], &[0, 255, 0, 255]);
        let expected = embedded(&[], &src.image);
        assert!(matches!(&t.result, Some(Ok(Made::Photo(p))) if p.stitches > 0));
        h.get_by_label("No separate background found. The whole picture is kept.");
        h.get_by_label("Place").click();
        h.run_steps(3);
        let doc = &h.state().ed.doc;
        assert_eq!(doc.shapes[0].photo.as_ref().unwrap().source, expected);
        assert_eq!(doc.shapes[0].params.no_background, Some(false));
        assert!(doc.plan().stitch_count() > 0);
    }

    #[test]
    fn removing_a_white_background_never_leaves_an_empty_trace() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::WHITE));
        wait_for_trace(&mut h);
        h.run_steps(3);
        assert!(traced(&h).shapes > 0);
        h.get_by_label("No separate background found. The whole picture is kept.");
        h.get_by_label("Remove background").click();
        h.run_steps(3);
        wait_for_trace(&mut h);
        assert!(h.state().trace.as_ref().unwrap().whole.is_none());
        assert!(traced(&h).shapes > 0);
    }

    /// A flat logo that fills the picture has no subject to find. Nothing
    /// is taken away, and the window says so (it showed bare cloth).
    #[test]
    fn a_picture_without_a_subject_stays_whole() {
        const KEPT: &str = "No separate background found. The whole picture is kept.";
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let mut image = egui::ColorImage::filled([100, 80], Color32::from_rgb(75, 0, 110));
        for y in 40..80 {
            for x in 0..100 {
                image[(x, y)] = Color32::BLACK;
            }
        }
        h.state_mut().open_pasted_image(&image);
        wait_for_trace(&mut h);
        h.run_steps(3);
        let whole = traced(&h);
        assert_eq!(whole.colors.len(), 2);
        let t = h.state().trace.as_ref().unwrap();
        assert!(!t.opts.remove_background && !t.flash.remove_background);
        // (What Vision answers for one: no need of it here.)
        t.mask.raw.set(Ok(None)).unwrap();
        h.get_by_label("Remove background").click();
        h.run_steps(3);
        wait_for_trace(&mut h);
        h.run_steps(3);
        assert_eq!(traced(&h).svg, whole.svg);
        assert!(h.state().trace.as_ref().unwrap().preview.is_some());
        h.get_by_label(KEPT);
        // As a photo too, and it's placed whole.
        h.get_by_label("Photo").click();
        h.run_steps(3);
        wait_for_trace(&mut h);
        h.run_steps(3);
        assert!(h.state().trace.as_ref().unwrap().flash.remove_background);
        h.get_by_label(KEPT);
        assert!(h.query_all_by_label("Tolerance").next().is_none());
        h.get_by_label("Place").click();
        h.run_steps(3);
        let doc = &h.state().ed.doc;
        assert_eq!(doc.shapes[0].params.no_background, Some(false));
        assert!(doc.plan().stitch_count() > 0);
    }

    /// Where the subject can't be looked for (no rembg), the window says
    /// why. Shapes stay whole; a photo's background goes by its color.
    #[test]
    fn a_background_that_cant_be_removed_says_why() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        wait_for_trace(&mut h);
        let t = h.state_mut().trace.as_mut().unwrap();
        t.mask.raw.set(Err("no rembg".into())).unwrap();
        t.opts.remove_background = true;
        t.flash.remove_background = true;
        wait_for_trace(&mut h);
        h.run_steps(3);
        assert_eq!(traced(&h).colors, vec![[255, 0, 0]]);
        h.get_by_label("Couldn't remove the background: no rembg");
        h.get_by_label("Photo").click();
        h.run_steps(3);
        assert!(h.query_all_by_label("Tolerance").next().is_some());
    }

    #[test]
    fn line_drawing_places_satin_strokes_instead_of_fills() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let pixels = (0..200 * 100)
            .map(|i| {
                if (30..160).contains(&(i % 200)) && (20..80).contains(&(i / 200)) {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                }
            })
            .collect();
        h.state_mut()
            .open_pasted_image(&egui::ColorImage::new([200, 100], pixels));
        wait_for_trace(&mut h);
        // Chosen above all that it changes, and left for Shapes again.
        h.get_by_label("Line Drawing").click();
        h.run_steps(3);
        let top = h.get_by_label("Line Drawing").rect().bottom();
        assert!(h.get_by_role_and_label(egui::accesskit::Role::Label, "Method").rect().top() > top);
        assert!(h.query_by_label("Sew thin lines as lines").is_none());
        for (name, drawing) in [("Photo", false), ("Line Drawing", true)] {
            h.get_by_label(name).click();
            h.run_steps(3);
            assert_eq!(h.state().trace.as_ref().unwrap().drawing, drawing);
        }
        wait_for_trace(&mut h);
        assert_eq!(traced(&h).shapes, 0);
        assert!(traced(&h).lines > 0);
        h.get_by_role_and_label(egui::accesskit::Role::Tab, "Satin").click();
        h.run_steps(2);
        wait_for_trace(&mut h);
        h.get_by_label("Place").click();
        h.run_steps(3);
        let doc = &h.state().ed.doc;
        assert!(!doc.shapes.is_empty());
        assert!(
            doc.shapes
                .iter()
                .all(|s| s.params.kind == Some(zigzag::params::Kind::Satin) && s.params.width == Some(1.5))
        );
    }

    #[test]
    fn cleanup_reuses_the_original_mask_and_rebuilds_the_preview() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.choose_model(Some(&crate::matte::U2NETP));
        t.opts.remove_background = true;
        let alpha = (0..8000).map(|i| if i % 100 < 30 { 70 } else { 255 }).collect();
        t.mask.raw.set(Ok(Some(alpha))).unwrap();
        let raw = t.mask.clone();
        wait_for_trace(&mut h);
        let t = h.state_mut().trace.as_mut().unwrap();
        assert_eq!(t.source().unwrap().image.rgba()[3], 255);
        t.cleanup.as_mut().unwrap().strength = 100.;
        wait_for_trace(&mut h);
        let t = h.state().trace.as_ref().unwrap();
        assert!(Arc::ptr_eq(&raw, &t.mask));
        assert_eq!(t.source().unwrap().image.rgba()[3], 0);
        assert_eq!(t.source().unwrap().image.rgba()[399], 255);
    }

    #[test]
    fn the_edited_view_keeps_its_crop_while_new_edits_are_prepared() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.choose_model(Some(&crate::matte::U2NETP));
        t.opts.remove_background = true;
        let alpha = (0..8000).map(|i| if i % 100 < 30 { 70 } else { 255 }).collect();
        t.mask.raw.set(Ok(Some(alpha))).unwrap();
        t.set_crop(Some([10, 0, 90, 80]));
        t.view = View::Edited;
        wait_for_trace(&mut h);
        let drawn = |h: &Harness<'_, Studio>, id: egui::TextureId| {
            h.output().shapes.iter().any(|s| s.shape.texture_id() == id)
        };
        let t = h.state().trace.as_ref().unwrap();
        let (edited, original) = (
            t.source().unwrap().thumbnail.as_ref().unwrap().id(),
            t.original.as_ref().unwrap().id(),
        );
        h.run_steps(1);
        assert!(drawn(&h, edited));
        // Dragging Strength prepares the cutout anew. Until it's ready the
        // view keeps the last cropped picture, not the whole original.
        let t = h.state_mut().trace.as_mut().unwrap();
        t.cleanup.as_mut().unwrap().strength = 100.;
        t.traced = Some(t.want());
        t.prepared = Arc::default();
        h.run_steps(1);
        assert!(!drawn(&h, original), "the uncropped original flashed in");
        assert!(drawn(&h, edited));
        // Once it's ready the new picture is shown.
        h.state_mut().trace.as_mut().unwrap().traced = None;
        wait_for_trace(&mut h);
        h.run_steps(1);
        let t = h.state().trace.as_ref().unwrap();
        let now = t.source().unwrap().thumbnail.as_ref().unwrap().id();
        assert!(now != edited && drawn(&h, now));
    }

    #[test]
    fn line_methods_preview_the_detected_ink_and_reset_to_threshold() {
        use zigzag::trace::LineMethod;
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let pixels = (0..200*100).map(|i|
            if (40..160).contains(&(i % 200)) && (20..80).contains(&(i / 200)) {
                Color32::DARK_RED
            } else {Color32::WHITE}
        ).collect();
        h.state_mut().open_pasted_image(&egui::ColorImage::new([200, 100], pixels));
        for method in LineMethod::ALL {
            let t = h.state_mut().trace.as_mut().unwrap();
            t.drawing = true;
            t.line_settings.method = Some(method);
            wait_for_trace(&mut h);
            let t = h.state().trace.as_ref().unwrap();
            let current = t.want();
            let mut changed = current.clone();
            changed.finder.as_mut().unwrap().threshold += 1.;
            assert!(current.same_blurs(&changed));
            changed.finder.as_mut().unwrap().blur += 0.5;
            assert!(!current.same_blurs(&changed));
            let mut cropped = current.clone();
            cropped.edits.crop = Some([1, 1, 100, 80]);
            assert!(!current.same_blurs(&cropped));
            assert!(t.source().unwrap().image.rgba().chunks_exact(4)
                .all(|p| p == [0,0,0,255] || p == [255;4]));
            assert!(traced(&h).lines > 0);
            assert_eq!(traced(&h).shapes, 0);
        }
        let want = h.state().trace.as_ref().unwrap().want();
        h.get_by_label("Place").click();
        h.run_steps(3);
        relink(&mut h);
        let svg = h.state().ed.doc.to_svg().unwrap();
        let doc = zigzag::document::Document::from_svg(&svg, "drawing", None).unwrap();
        h.state_mut().set_document(doc);
        h.state_mut().edit_trace(0);
        wait_for_trace(&mut h);
        let t = h.state_mut().trace.as_mut().unwrap();
        assert!(t.want() == want);
        t.reset();
        assert!(!t.drawing && t.line_settings.method.is_none());
        assert!(t.models.choice.is_none() && t.cleanup.is_none());
    }

    /// On a Mac, Vision finds the subject: there's no model to choose.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_mac_has_no_model_to_choose() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        h.state_mut().trace.as_mut().unwrap().opts.remove_background = true;
        h.run_steps(5);
        assert!(models::AVAILABLE.is_empty());
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Label, "Model").is_none());
        assert!(h.state().trace.as_ref().unwrap().models.choice.is_none());
    }

    #[test]
    fn required_download_stays_visible_with_background_settings_collapsed() {
        // Use a distinct filename so this works even if IS-Net is installed.
        const MISSING: crate::matte::Model = crate::matte::Model {
            file: "missing-test-file.onnx",
            ..crate::matte::ISNET
        };
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        wait_for_trace(&mut h);
        h.run_steps(3);
        h.get_by_label("Expand · Remove background").click();
        h.run_steps(3);
        // Simulate choosing a model even on systems that use Vision.
        let t = h.state_mut().trace.as_mut().unwrap();
        t.choose_model(Some(&MISSING));
        assert!(t.models.pending());
        h.get_by_label("Collapse · Remove background").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("Download ").is_none());
        h.get_by_label("Remove background").click();
        h.run_steps(8);
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.finds_subject() && t.models.pending() && t.mask.missing());
        assert!(h.query_by_label_contains("Download ").is_some(), "Trace is waiting for a hidden Download button");
    }

    #[test]
    fn background_details_open_without_enabling_removal_or_retracing() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        wait_for_trace(&mut h);
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        let asked = t.asked;
        assert!(!t.remove_background() && t.needs_mask());
        assert!(h.query_by_label("Clean up").is_none());
        let row = h.get_by_label("Remove background").rect();
        let divider = |h: &Harness<'_, Studio>| {
            let above = h.get_by_label("Order for sewing").rect();
            h.output().shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::LineSegment { points: [a, b], .. }
                    if (a.x - row.left()).abs() < 1. && b.x > row.right()
                    && a.y == b.y && a.y > above.bottom() && a.y < row.top()
            ))
        };
        assert!(!divider(&h));
        let expand = h.get_by_label("Expand · Remove background");
        let gap = expand.rect().left() - row.right();
        assert!((0.0..=space::S).contains(&gap));
        expand.click();
        h.run_steps(3);
        assert_eq!(h.get_by_label("Remove background").rect(), row);
        assert!(!divider(&h));
        h.get_by_label("Clean up").click();
        h.run_steps(3);
        let t = h.state().trace.as_ref().unwrap();
        assert!(!t.opts.remove_background && !t.flash.remove_background);
        assert!(t.cleanup.is_some() && t.mask.missing());
        assert_eq!(t.asked, asked);
        t.mask.raw.set(Ok(Some(vec![255; 8000]))).unwrap();
        h.get_by_label("Remove background").click();
        h.run_steps(3);
        wait_for_trace(&mut h);
        let asked = h.state().trace.as_ref().unwrap().asked;
        assert!(!divider(&h));
        h.get_by_label("Collapse · Remove background").click();
        h.run_steps(3);
        assert!(!divider(&h));
        assert!(h.query_by_label("Clean up").is_none());
        let t = h.state().trace.as_ref().unwrap();
        assert!(t.opts.remove_background && t.flash.remove_background && t.cleanup.is_some());
        assert_eq!(t.asked, asked);
    }

    // (The Model row, which a Mac hasn't: see a_mac_has_no_model_to_choose.)
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn background_fields_line_up_with_the_main_settings() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.opts.remove_background = true;
        let _ = t.mask.raw.set(Ok(Some(vec![255; 8000])));
        t.cleanup = Some(MaskOptions::default());
        h.run_steps(5);
        let left = |name: &str| h.get_by_label(name).rect().left();
        let label = |name: &str| h.get_by_role_and_label(egui::accesskit::Role::Label, name).rect();
        for name in ["Model", "Mask", "Strength", "Fill gaps"] {
            assert!((label(name).right() - label("Ignore specks").right()).abs() < 1., "{name}");
        }
        let row = label("Model").center().y;
        let menu = h
            .query_all_by_role(egui::accesskit::Role::ComboBox)
            .map(|n| n.rect())
            .find(|r| (r.center().y - row).abs() < 3.)
            .unwrap()
            .left();
        assert!((menu - label("Ignore specks").right() - space::S).abs() < 1.);
        for name in ["Clean up", "Keep detached parts"] {
            assert!((left(name) - menu).abs() < 1., "{name}: {} {menu}", left(name));
        }
        // Nothing moves over for the row that keeping them adds.
        h.state_mut().trace.as_mut().unwrap().cleanup.as_mut().unwrap().keep_all = true;
        h.run_steps(5);
        assert!(h.query_by_label("Smallest").is_some());
        assert!((h.get_by_label("Clean up").rect().left() - menu).abs() < 1.);
    }

    #[test]
    fn the_parts_of_a_new_trace_are_selected_one_by_one() {
        for (target, button) in [(Target::Open, "Open"), (Target::Place, "Place")] {
            let mut h = Harness::builder()
                .with_size(Vec2::new(1400., 1000.))
                .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
            let pixels = (0..8000).map(|i| if i % 100 < 50 { Color32::RED } else { Color32::BLUE }).collect();
            h.state_mut().open_pasted_image(&egui::ColorImage::new([100, 80], pixels));
            let t = h.state_mut().trace.as_mut().unwrap();
            t.target = target;
            t.opts.remove_background = false;
            wait_for_trace(&mut h);
            let t = h.state_mut().trace.take().unwrap();
            let Some(Ok(made)) = &t.result else { panic!("no trace") };
            h.state_mut().finish_trace(made, &t);
            h.run_steps(3);
            let s = h.state_mut();
            assert!(s.ed.doc.shapes.len() >= 2, "{button}");
            assert!(!s.ed.doc.to_svg().unwrap().contains("data:image"));
            for i in 0..s.ed.doc.shapes.len() {
                s.ed.click_select(i, false, false);
                assert_eq!(s.sel_indices(), [i], "{button}");
                assert!(s.has_editable_path());
            }
        }
    }

    #[test]
    fn cropping_a_placed_trace_keeps_its_scale_and_its_threads() {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        // Two halves, to the picture's edges.
        let pixels = (0..8000).map(|i| if i % 100 < 50 { Color32::RED } else { Color32::BLUE }).collect();
        h.state_mut().open_pasted_image(&egui::ColorImage::new([100, 80], pixels));
        h.state_mut().trace.as_mut().unwrap().opts.remove_background = false;
        wait_for_trace(&mut h);
        h.get_by_label("Place").click();
        h.run_steps(3);
        relink(&mut h);
        let size = |h: &Harness<'_, Studio>| {
            let mut b = zigzag::geom::Bounds::empty();
            for s in &h.state().ed.doc.shapes {
                let one = zigzag::svg::shapes_bounds(std::slice::from_ref(s));
                b.add(one.min);
                b.add(one.max);
            }
            (b.width(), b.height())
        };
        let before = size(&h);
        let red = h.state().ed.doc.shapes.iter().position(|s| s.color[0] > s.color[2]).unwrap();
        h.state_mut().ed.doc.shapes[red].color = [1, 2, 3];
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[red].color, [1, 2, 3], "its thread changes");
        for (crop, w) in [(Some([0, 0, 50, 80]), 0.5), (None, 1.)] {
            h.state_mut().edit_trace(0);
            h.state_mut().trace.as_mut().unwrap().set_crop(crop);
            wait_for_trace(&mut h);
            let t = h.state_mut().trace.take().unwrap();
            let Some(Ok(made)) = &t.result else { panic!("no trace") };
            h.state_mut().apply_trace(&t, made).unwrap();
            h.run_steps(3);
            relink(&mut h);
            let now = size(&h);
            assert!((now.0 - before.0 * w).abs() < 8. && (now.1 - before.1).abs() < 8., "{now:?} {before:?}");
            assert!(h.state().ed.doc.shapes.iter().any(|s| s.color == [1, 2, 3]));
        }
        // Reset shows the whole picture at the same scale.
        h.state_mut().edit_trace(0);
        let t = h.state_mut().trace.as_mut().unwrap();
        let w = t.opts.width_mm;
        t.set_crop(Some([0, 0, 25, 80]));
        assert!((t.opts.width_mm - w / 4.).abs() < 1e-9);
        t.reset();
        assert!((t.opts.width_mm - w).abs() < 1e-9 && t.edits.crop.is_none());
    }

    #[test]
    fn trace_dimensions_follow_the_units_preference_without_resizing() {
        use crate::units::Unit;
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200., 900.))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.state_mut().open_pasted_image(&egui::ColorImage::filled([100, 80], Color32::RED));
        let trace = h.state_mut().trace.as_mut().unwrap();
        trace.opts.width_mm = 101.6;
        trace.set_crop(Some([0, 10, 100, 60]));
        for (mode, drawing) in [(Mode::Shapes, false), (Mode::Shapes, true), (Mode::Photo, false)] {
            let trace = h.state_mut().trace.as_mut().unwrap();
            (trace.mode, trace.drawing) = (mode, drawing);
            wait_for_trace(&mut h);
            let asked = h.state().trace.as_ref().unwrap().asked;
            for (unit, width, height) in [
                (Unit::Mm, "101.6 mm", "× 50.8 mm"),
                (Unit::Cm, "10.16 cm", "× 5.08 cm"),
                (Unit::Pt, "288.0 pt", "× 144 pt"),
                (Unit::Px, "384.0 px", "× 192 px"),
                (Unit::In, "4.000 in", "× 2 in"),
            ] {
                h.state_mut().set_units(unit);
                h.run_steps(3);
                let field = h.get_by_role_and_label(egui::Role::SpinButton, "Width");
                assert_eq!(field.accesskit_node().value().as_deref(), Some(width));
                h.get_by_label(height);
                let trace = h.state().trace.as_ref().unwrap();
                assert_eq!((trace.opts.width_mm, trace.asked), (101.6, asked));
            }
        }
        // With inches selected, typing a bare width also updates the cropped height.
        h.get_by_role_and_label(egui::Role::SpinButton, "Width").click();
        h.run_steps(3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.event(egui::Event::Text("2.5".into()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        h.get_by_label("× 1.25 in");
        h.state_mut().set_units(Unit::Mm);
        h.run_steps(3);
        let width = h.get_by_role_and_label(egui::Role::SpinButton, "Width");
        assert_eq!(width.accesskit_node().value().as_deref(), Some("63.5 mm"));
        assert!((h.state().trace.as_ref().unwrap().opts.width_mm - 63.5).abs() < 1e-9);
    }

    #[test]
    fn only_new_traces_offer_a_width_in_shapes_and_photo() {
        let mut studio = Studio::with_file(None, None);
        studio.open_pasted_image(&egui::ColorImage::filled([80, 60], Color32::RED));
        let mut h = Harness::builder()
            .with_size(Vec2::new(480., 900.))
            .build_ui_state(
                |ui, t: &mut TraceUi| t.controls(ui, &[]),
                studio.trace.take().unwrap(),
            );
        for mode in [Mode::Shapes, Mode::Photo] {
            h.state_mut().mode = mode;
            h.state_mut().editing = None;
            h.run_steps(3);
            assert!(h.query_all_by_label("Width").next().is_some());
            h.state_mut().editing = Some(("Trace-1".into(), 1));
            h.run_steps(3);
            assert!(h.query_all_by_label("Width").next().is_none());
        }
    }

    #[test]
    fn edit_trace_restores_the_mask_and_apply_and_conversion_each_undo_once() {
        use crate::app::History;
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400., 1000.))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        let pixels = (0..8000).map(|i| if i % 100 < 60 {
            Color32::RED
        } else {
            Color32::BLUE
        }).collect();
        h.state_mut().open_pasted_image(&egui::ColorImage::new([100, 80], pixels));
        let t = h.state_mut().trace.as_mut().unwrap();
        t.choose_model(Some(&crate::matte::U2NETP));
        t.opts.remove_background = true;
        t.edits.hue = 20.;
        t.set_crop(Some([10, 0, 90, 80]));
        t.cleanup.as_mut().unwrap().strength = 80.;
        t.mask.raw.set(Ok(Some((0..8000).map(|i| if i % 100 < 30 { 70 } else { 255 }).collect()))).unwrap();
        wait_for_trace(&mut h);
        let want = h.state().trace.as_ref().unwrap().want();
        h.get_by_label("Place").click();
        h.run_steps(3);
        relink(&mut h);
        let svg = h.state().ed.doc.to_svg().unwrap();
        let doc = zigzag::document::Document::from_svg(&svg, "test", None).unwrap();
        let id = doc.trace_id(0).unwrap().to_owned();
        let saved = doc.saved_trace(&id).unwrap();
        assert!(doc.trace_members(&id).len() >= 2);
        h.state_mut().set_document(doc);
        h.state_mut().set_selection(&[0]);
        h.run_steps(3);
        h.get_by_label("Edit Trace").click();
        h.run_steps(3);
        wait_for_trace(&mut h);
        let t = h.state_mut().trace.as_mut().unwrap();
        assert!(t.want() == want);
        assert_eq!(t.mask.raw.get().unwrap().as_ref().unwrap().as_ref().unwrap()[0], 70);
        t.opts.detail = 33.;
        wait_for_trace(&mut h);
        let row = h.get_by_label("Reset to Defaults").rect().center().y;
        h.query_all_by_label("Apply")
            .find(|n| (n.rect().center().y - row).abs() < 3.)
            .unwrap()
            .click();
        h.run_steps(3);
        assert!(h.state().trace.is_none(), "{}", h.state().ws.status);
        relink(&mut h);
        assert_ne!(h.state().ed.doc.saved_trace(&id).unwrap().settings, saved.settings);
        assert!(h.state_mut().apply_history(History::Undo));
        assert_eq!(h.state().ed.doc.saved_trace(&id).unwrap().settings, saved.settings);
        h.state_mut().set_selection(&[0]);
        h.run_steps(3);
        h.get_by_label("Convert to Stitches").click();
        h.run_steps(3);
        assert!(h.state().ed.doc.trace_id(0).is_none());
        assert!(!h.state().ed.doc.to_svg().unwrap().contains("data:image"));
        assert!(h.state_mut().apply_history(History::Undo));
        assert_eq!(h.state().ed.doc.saved_trace(&id).unwrap().mask, saved.mask);

        h.state_mut().dock.task_bar = false;
        h.state_mut().set_selection(&[]);
        h.run_steps(3);
        let at = crate::app::tests::screen_center(&h, 0);
        crate::app::tests::double_click(&mut h, at);
        let studio = h.state();
        assert!(studio.trace.is_some(), "double-click at {at:?}, hover {:?}, selection {:?}, status {}",
            studio.ws.hovered, studio.sel_indices(), studio.ws.status);
        assert!(studio.trace.as_ref().unwrap().want() == want);
        assert!(h.state().ed.isolated.is_empty());

        // A flag from a single Layers row applies to the entire trace.
        h.state_mut().trace = None;
        for flag in [crate::commands::Flag::Hide, crate::commands::Flag::Lock] {
            h.state_mut().set_flag(&[0], flag, true);
            h.run_steps(3);
            let members = h.state().ed.doc.trace_members(&id);
            assert!(h.state().flagged(&members, flag));
            h.state_mut().set_flag(&[0], flag, false);
            h.run_steps(3);
            assert!(members.iter().all(|&i| !h.state().flagged(&[i], flag)));
        }
    }
}
