//! Stitches drawn by the GPU.
//!
//! Each color block's thread segments go into a vertex buffer once, in
//! design units, and stay there until the block changes (a new plan).
//! Every frame is then a handful of uniforms per block: panning, zooming,
//! dragging and scaling never touch the stitch data, and the stitch player
//! just draws fewer instances. The shader turns each segment into a quad
//! of the thread's width and shades it like a round thread (or a thin
//! contrasting line, in the Lines view), with antialiased edges.
//!
//! This module is the part both renderers share: which blocks are on the
//! GPU, and what each frame draws ([`FrameDraw`]). The drawing itself is
//! [`opengl`] (glow, GLSL) or, with the `wgpu` feature and
//! `ZIGZAG_RENDERER=wgpu`, [`webgpu`] (wgpu, WGSL: Metal, Vulkan, DX12),
//! which has no OpenGL in it, for the iPad.
//!
//! The painter's [`crate::canvas::draw_design_cached`] remains for the
//! tests (no GPU there) and for a context without the needed GL.

mod opengl;
#[cfg(feature = "wgpu")]
mod webgpu;

use crate::canvas::{DrawOptions, StitchView, View, color32, contrasting};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use zigzag::design::Design;
use zigzag::geom::{Bounds, P};

// One periodic, colorless yarn material shared by both GPU backends.
// The alpha silhouette and the ply relief are baked once, not per pixel.
// Each level is a box-filtered copy of the previous one.
const MATERIAL_SIZE: [u32; 2] = [256, 64];
const MATERIAL_LEVELS: u32 = MATERIAL_SIZE[0].ilog2() + 1;

// Two channels suffice: relief and coverage. Keep the same mip chain
// on GL and WebGPU, without storing three copies of the luminance.
fn thread_material(satin: bool) -> Vec<u8> {
    let [mut w, mut h] = MATERIAL_SIZE;
    let mut data = Vec::with_capacity((w * h * 8 / 3 + 8) as usize);
    for y in 0..h {
        for x in 0..w {
            let phase = (x as f32 + 0.5) / w as f32 * std::f32::consts::TAU;
            let v = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
            let center = 0.040 * phase.sin();
            let width = if satin {
                // A fuller strand with less pronounced grooves.
                0.965 + 0.025 * (phase * 2.0).cos()
            } else {
                0.925 + 0.070 * (phase * 2.0).cos()
                    + 0.012 * (phase * 3.0 + 0.6).sin()
            };
            let alpha = ((width - (v - center).abs()) * h as f32 * 0.5 + 0.5).clamp(0.0, 1.0);
            let across = ((v - center) / width).clamp(-1.0, 1.0);
            let twist = (phase * 2.0 + across * 2.6).cos();
            let groove = (0.5 + 0.5 * twist).powi(2);
            let relief = if satin {
                // Keep the ply texture; darken the sides of the rounded strand.
                0.96 - 0.14 * groove + 0.045 * (phase + across * 1.7).cos()
                    - 0.10 * across * across
            } else {
                0.98 - 0.26 * groove
                    + 0.025 * (phase * 8.0 + across * 9.0).cos()
            };
            data.extend([
                (255.0 * relief.clamp(0.0, 1.0)).round() as u8,
                (alpha * 255.0).round() as u8,
            ]);
        }
    }
    let mut start = 0;
    while w > 1 || h > 1 {
        let nw = (w / 2).max(1);
        let nh = (h / 2).max(1);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..2 {
                    let mut sum = 0u32;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let i = ((2 * y + dy).min(h - 1) * w + (2 * x + dx).min(w - 1)) * 2 + c;
                            sum += data[start + i as usize] as u32;
                        }
                    }
                    data.push(((sum + 2) / 4) as u8);
                }
            }
        }
        start += (w * h * 2) as usize;
        w = nw;
        h = nh;
    }
    data
}

/// Frames a block's buffers may go unused before they're freed.
const KEEP_FRAMES: u64 = 240;

/// The GPU side of the stitch renderer: owned by the studio, shared with
/// each frame's paint callback.
pub struct StitchGpu {
    backend: Backend,
    /// Per slot (the design, the design as sent to the machine): each
    /// block's content hash and bounds, for the plan generation.
    keys: Vec<Option<(u64, Vec<BlockInfo>)>>,
    /// The Realistic look was built (see [`StitchGpu::realistic`]).
    realistic: bool,
}

struct BlockInfo {
    key: u64,
    bounds: Bounds,
    materials: Option<Arc<[MaterialSpan]>>,
}

impl BlockInfo {
    // Conservative bounds of the *whole* block, through the same affine
    // as the shader. Include the thread and the antialiasing fringe.
    fn visible(&self, view: &View, rect: Rect, clip: Rect, m: zigzag::geom::Affine, pad: f32) -> bool {
        if self.bounds.is_empty() {
            return false;
        }
        let mut screen = Rect::NOTHING;
        for x in [self.bounds.min.x, self.bounds.max.x] {
            for y in [self.bounds.min.y, self.bounds.max.y] {
                screen.extend_with(view.to_screen(rect, zigzag::geom::affine_apply(m, P::new(x, y))));
            }
        }
        screen.expand(pad).intersects(clip)
    }
}

enum Backend {
    Gl(Arc<Mutex<opengl::GlState>>),
    #[cfg(feature = "wgpu")]
    Wgpu(Arc<Mutex<webgpu::WgpuState>>),
}

/// The blocks on the GPU, `B` being a backend's buffers for one.
struct Store<B> {
    blocks: HashMap<u64, Resident<B>>,
    /// Uploaded on the render thread at the next paint: (key, the frame
    /// it was last wanted, its segments and points).
    pending: Vec<(u64, u64, Vec<f32>, Vec<f32>)>,
    /// Upload every block again at the next paint (the upload bench).
    flush: bool,
}

struct Resident<B> {
    bufs: B,
    n_segs: u32,
    n_pts: u32,
    used: u64,
}

impl<B> Store<B> {
    fn new() -> Self {
        Store {
            blocks: HashMap::new(),
            pending: Vec::new(),
            flush: false,
        }
    }

    /// This frame draws block `key`: keep it, or have it uploaded.
    fn want(&mut self, key: u64, blk: &zigzag::design::Block, frame: u64) {
        if let Some(b) = self.blocks.get_mut(&key)
            && !self.flush
        {
            b.used = frame;
        } else if let Some(p) = self.pending.iter_mut().find(|p| p.0 == key) {
            p.1 = frame;
        } else {
            let (segs, pts) = block_data(blk);
            self.pending.push((key, frame, segs, pts));
        }
    }

    /// Before a frame's wants: uploads waiting while no paint ran (a canvas
    /// hidden, say) that no frame since wanted are dropped, so a design
    /// changing meanwhile doesn't pile up its every version.
    fn drop_unwanted(&mut self, frame: u64) {
        self.pending.retain(|p| p.1 + 2 >= frame);
    }

    /// Block `key` is the design's but not drawn this frame (the player
    /// hasn't reached it, or it's hidden): kept if it's here, not uploaded.
    fn keep(&mut self, key: u64, frame: u64) {
        if let Some(b) = self.blocks.get_mut(&key) {
            b.used = frame;
        }
    }

    /// On the render thread: make the pending blocks' buffers (`make`),
    /// and hand blocks unused for a while to `free`.
    fn sync(
        &mut self,
        frame: u64,
        mut make: impl FnMut(&[f32], &[f32]) -> Option<B>,
        mut free: impl FnMut(B),
    ) {
        let pending = std::mem::take(&mut self.pending);
        if std::mem::take(&mut self.flush) {
            for (_, b) in self.blocks.drain() {
                free(b.bufs);
            }
        }
        if !pending.is_empty() {
            let at = std::time::Instant::now();
            let mut bytes = 0;
            for (key, _, segs, pts) in pending {
                let Some(bufs) = make(&segs, &pts) else {
                    continue;
                };
                bytes += 4 * (segs.len() + pts.len());
                self.blocks.insert(
                    key,
                    Resident {
                        bufs,
                        n_segs: (segs.len() / 4) as u32,
                        n_pts: (pts.len() / 2) as u32,
                        used: frame,
                    },
                );
            }
            bench::uploaded(bytes, at.elapsed());
        }
        let stale: Vec<u64> = self
            .blocks
            .iter()
            .filter(|(_, b)| b.used + KEEP_FRAMES < frame)
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            if let Some(b) = self.blocks.remove(&k) {
                free(b.bufs);
            }
        }
    }

    /// Bytes of stitch data on the GPU.
    fn bytes(&self) -> usize {
        self.blocks
            .values()
            .map(|b| 16 * b.n_segs as usize + 8 * b.n_pts as usize)
            .sum()
    }
}

/// One block's draw for a frame.
struct Cmd {
    key: u64,
    materials: Option<Arc<[MaterialSpan]>>,
    /// Segments (and points) to draw: fewer than the block has when the
    /// player is part way through it.
    segs: u32,
    pts: u32,
    color: [f32; 4],
    /// Design → canvas points: linear part (column major) and origin.
    lin: [f32; 4],
    origin: [f32; 2],
}

/// A contiguous range of instances in the existing segment buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MaterialSpan {
    end: u32,
    satin: bool,
}

impl Cmd {
    /// Preserve sewing order and clip to the player's current segment count.
    fn material_ranges(&self, count: u32) -> impl Iterator<Item = (Range<u32>, bool)> + '_ {
        let spans = self.materials.as_deref().unwrap_or(&[]);
        let mut start = 0;
        spans.iter().copied().chain(std::iter::once(MaterialSpan { end: count, satin: false }))
            .filter_map(move |span| {
                let end = span.end.min(count);
                let range = start..end;
                start = end;
                (!range.is_empty()).then_some((range, span.satin))
            })
    }
}

/// Use the owner of each segment's ending point. Metadata is optional
/// (e.g. imported machine files); unknown stitches use the general yarn.
fn material_spans(block: &zigzag::design::Block, owners: &[Vec<(usize, usize)>], satin: &HashSet<usize>) -> Option<Arc<[MaterialSpan]>> {
    if satin.is_empty() { return None; }
    let mut spans: Vec<MaterialSpan> = Vec::new();
    let mut offset = 0;
    for (i, run) in block.runs.iter().enumerate() {
        let count = run.pts.len().saturating_sub(1) as u32;
        let mut start = 0;
        let mut is_satin = false;
        let mut push = |end: u32, satin: bool| {
            if let Some(last) = spans.last_mut().filter(|last| last.satin == satin) {
                last.end = end;
            } else {
                spans.push(MaterialSpan { end, satin });
            }
        };
        if let Some(owners) = owners.get(i) {
            for &(point, shape) in owners {
                let end = (point.saturating_sub(1) as u32).min(count);
                if end > start {
                    push(offset + end, is_satin);
                    start = end;
                }
                is_satin = satin.contains(&shape);
            }
        }
        if start < count {
            push(offset + count, is_satin);
        }
        offset += count;
    }
    // No special material: one draw, no allocation in the hot path.
    spans.iter().any(|span| span.satin).then(|| spans.into())
}

struct FrameDraw {
    cmds: Vec<Cmd>,
    size: [f32; 2],
    ppp: f32,
    /// Half the thread width, points.
    half: f32,
    /// Round-thread shading (else a flat line).
    shade: bool,
    realistic: bool,
    /// Strength of the resolved fiber and silhouette detail.
    fiber_detail: f32,
    /// Needle points' radius (points), in the Lines view when zoomed in.
    point_r: Option<f32>,
}

/// Fiber relief fades in only once a strand is resolved. Broad lighting
/// stays visible at smaller sizes, independently of the fiber detail.
fn thread_detail(w: f32, ppp: f32) -> f32 {
    let t = ((w * ppp.max(0.5) - 4.0) / 5.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl FrameDraw {
    // The Realistic shader uses the same uniform slot for its broad
    // lighting strength. Compute it once per draw, not per fragment.
    fn lighting_or_aa(&self, aa: f32) -> f32 {
        if self.realistic {
            let (px, _) = self.px_aa();
            let t = ((self.half / px - 0.5 - 0.35) / 0.95).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        } else {
            aa
        }
    }

    fn detail_or_shade(&self) -> f32 {
        if self.realistic {
            self.fiber_detail
        } else if self.shade {
            1.0
        } else {
            0.0
        }
    }

    /// Antialiasing: one device pixel (in points), and that as a fraction
    /// of the half width.
    fn px_aa(&self) -> (f32, f32) {
        let px = 1.0 / self.ppp.max(0.5);
        (px, (px / self.half).clamp(0.05, 1.0))
    }
}

/// Whether this build has the wgpu renderer (the `wgpu` feature, part of
/// `gui`).
pub const HAS_WGPU: bool = cfg!(feature = "wgpu");

/// Set on a launch that fell back to the other renderer (see `main`):
/// the status bar's message.
pub const FALLBACK_ENV: &str = "ZIGZAG_RENDERER_FALLBACK";

/// What draws the window: eframe's renderer, picked at launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    Wgpu,
    OpenGl,
}

impl Renderer {
    pub fn other(self) -> Renderer {
        match self {
            Renderer::Wgpu => Renderer::OpenGl,
            Renderer::OpenGl => Renderer::Wgpu,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Renderer::Wgpu => "wgpu",
            Renderer::OpenGl => "opengl",
        }
    }

    pub fn eframe(self) -> eframe::Renderer {
        match self {
            #[cfg(feature = "wgpu")]
            Renderer::Wgpu => eframe::Renderer::Wgpu,
            _ => eframe::Renderer::Glow,
        }
    }
}

/// A renderer's name in Settings and the status bar: wgpu by what it
/// draws with on this system.
pub fn label(r: Renderer) -> &'static str {
    match r {
        Renderer::OpenGl => "OpenGL",
        Renderer::Wgpu if cfg!(any(target_os = "macos", target_os = "ios")) => "Metal",
        Renderer::Wgpu if cfg!(windows) => "DirectX",
        Renderer::Wgpu => "Vulkan",
    }
}

/// The renderer a choice in Settings comes to on this computer (OpenGL
/// whenever the build has no wgpu).
pub fn resolve(choice: crate::settings::RendererChoice) -> Renderer {
    use crate::settings::RendererChoice;
    let r = match choice {
        RendererChoice::Automatic => crate::automatic_renderer(std::env::consts::OS),
        RendererChoice::Wgpu => Renderer::Wgpu,
        RendererChoice::OpenGl => Renderer::OpenGl,
    };
    if HAS_WGPU { r } else { Renderer::OpenGl }
}

/// The renderer to launch with: `ZIGZAG_RENDERER` (`wgpu` or `opengl`,
/// for testing) if set, else the choice in Settings.
pub fn launch_renderer(choice: crate::settings::RendererChoice) -> Renderer {
    let forced = std::env::var("ZIGZAG_RENDERER")
        .ok()
        .and_then(|v| crate::settings::RendererChoice::from_id(&v.to_ascii_lowercase()));
    resolve(forced.unwrap_or(choice))
}

impl StitchGpu {
    /// Set up on the GL context (at app start). Err: the context can't
    /// do it, and the painter draws the stitches instead.
    pub fn new(gl: Arc<eframe::glow::Context>) -> Result<Self, String> {
        Ok(Self::with(Backend::Gl(Arc::new(Mutex::new(
            opengl::GlState::new(gl)?,
        )))))
    }

    /// Set up on wgpu's device (at app start). Err: as [`StitchGpu::new`].
    #[cfg(feature = "wgpu")]
    pub fn new_wgpu(rs: &eframe::egui_wgpu::RenderState) -> Result<Self, String> {
        Ok(Self::with(Backend::Wgpu(Arc::new(Mutex::new(
            webgpu::WgpuState::new(rs)?,
        )))))
    }

    fn with(backend: Backend) -> Self {
        let realistic = match &backend {
            Backend::Gl(s) => s.lock().is_ok_and(|s| s.has_realistic()),
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(s) => s.lock().is_ok_and(|s| s.has_realistic()),
        };
        StitchGpu {
            backend,
            keys: vec![None, None],
            realistic,
        }
    }

    /// Whether this GPU can draw the Realistic thread (View › Realistic
    /// Thread): where its shader wouldn't build, Simple draws.
    pub fn realistic(&self) -> bool {
        self.realistic
    }

    /// Which renderer draws, for the status bar and the benches.
    pub fn backend_name(&self) -> &'static str {
        match &self.backend {
            Backend::Gl(_) => "OpenGL",
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(_) => "wgpu",
        }
    }

    /// Free everything on the GPU (app exit).
    pub fn destroy(&mut self) {
        match &self.backend {
            Backend::Gl(s) => {
                if let Ok(mut s) = s.lock() {
                    s.destroy();
                }
            }
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(s) => {
                if let Ok(mut s) = s.lock() {
                    s.store.blocks.clear();
                }
            }
        }
    }

    /// Forget every block, so the next frame uploads them all again (the
    /// upload bench).
    pub fn forget_all(&mut self) {
        match &self.backend {
            Backend::Gl(s) => {
                if let Ok(mut s) = s.lock() {
                    s.store.flush = true;
                }
            }
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(s) => {
                if let Ok(mut s) = s.lock() {
                    s.store.flush = true;
                }
            }
        }
    }

    /// Bytes of stitch data on the GPU.
    pub fn bytes(&self) -> usize {
        match &self.backend {
            Backend::Gl(s) => s.lock().map(|s| s.store.bytes()).unwrap_or(0),
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(s) => s.lock().map(|s| s.store.bytes()).unwrap_or(0),
        }
    }

    /// Draw the design's stitches into `rect` (the painter's clip
    /// applies). `slot` tells designs apart (0: the document's plan, 1:
    /// the plan sent to the machine) and `generation` changes whenever
    /// that design does. Returns where the last stitch drawn is, for
    /// the needle.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        view: &View,
        d: &Design,
        opt: &DrawOptions,
        slot: usize,
        generation: u64,
        realistic_thread: bool,
    ) -> Option<Pos2> {
        // (The window's frame, however many times a frame draws stitches:
        // the sewing view and review panes draw more than once.)
        let frame = painter.ctx().cumulative_frame_nr();
        if self.keys.len() <= slot {
            self.keys.resize_with(slot + 1, || None);
        }
        let fresh = matches!(&self.keys[slot], Some((g, k)) if *g == generation && k.len() == d.blocks.len());
        if !fresh {
            let satin: HashSet<_> =
                d.satin_columns.iter().map(|&(shape, _, _)| shape).collect();
            let blocks = d.blocks.iter().enumerate().map(|(k, block)| {
                let mut info = block_info(block);
                info.materials = material_spans(
                    block, d.stitch_shapes.get(k).map_or(&[], Vec::as_slice), &satin,
                );
                info
            }).collect();
            self.keys[slot] = Some((generation, blocks));
        }
        let keys: &[BlockInfo] = self.keys[slot]
            .as_ref()
            .map(|(_, k)| k.as_slice())
            .unwrap_or(&[]);

        let s = view.scale as f64 / 10.0;
        let w = (opt.thread_mm * view.scale).max(1.0);
        let lines = opt.view == StitchView::Lines;
        let ppp = painter.ctx().pixels_per_point();
        let detail = crate::canvas::detail(painter.ctx());
        let fiber_detail = thread_detail(w, ppp);
        let realistic = !lines && realistic_thread && self.realistic;
        let clip = painter.clip_rect().intersect(rect);
        let pad = w * 0.5 + 2.0 / ppp.max(0.5) + 1.0;
        let point_r = (lines && crate::canvas::needle_points(detail, view))
            .then(|| (view.scale * 0.06).clamp(1.2, 2.2));
        // (The needle points are culled with their block.)
        let pad = pad.max(point_r.map_or(0.0, |r| r + 1.5));
        let mut remaining = opt.limit;
        let mut cmds = Vec::with_capacity(d.blocks.len());
        let mut wanted = Vec::with_capacity(d.blocks.len());
        let mut kept = Vec::new();
        let mut last: Option<Pos2> = None;
        let mut jumps: Vec<egui::Shape> = Vec::new();
        let jump_stroke = Stroke::new(1.0, Color32::from_gray(140));

        for (k, blk) in d.blocks.iter().enumerate() {
            if remaining == 0 {
                kept.push(keys[k].key);
                continue;
            }
            if opt.hides_block(d, k) {
                kept.push(keys[k].key);
                remaining = remaining.saturating_sub(blk.runs.iter().map(|r| r.pts.len()).sum());
                last = None;
                continue;
            }
            // The gesture's transform, when this block is being moved.
            let (m, moved) = match &opt.moving {
                Some((on, m)) if on.get(k).copied().unwrap_or(false) => (*m, true),
                _ => (zigzag::geom::IDENTITY, false),
            };
            let at = |p: P| view.to_screen(rect, zigzag::geom::affine_apply(m, p));
            let key = keys[k].key;
            wanted.push((key, blk));
            // How much of the block the player shows, and the jumps
            // between its runs (thin dashed lines, drawn by the painter).
            let mut n_segs = 0u32;
            let mut n_pts = 0u32;
            for run in &blk.runs {
                if remaining == 0 {
                    break;
                }
                let n = run.pts.len().min(remaining);
                remaining -= n;
                n_segs += n.saturating_sub(1) as u32;
                n_pts += n as u32;
                if let (Some(a), Some(&b)) = (last, run.pts.first())
                    && opt.show_jumps
                {
                    let b = at(b);
                    if a.distance(b) > 1.0 {
                        crate::canvas::dashed_within(
                            &mut jumps,
                            &[a, b],
                            painter.clip_rect(),
                            jump_stroke,
                            4.0,
                            3.0,
                        );
                    }
                }
                last = n
                    .checked_sub(1)
                    .and_then(|i| run.pts.get(i))
                    .map(|&p| at(p))
                    .or(last);
            }
            let color = if lines {
                contrasting(blk.color, opt.background)
            } else {
                color32(blk.color)
            };
            let c = color.to_normalized_gamma_f32();
            // Design p → canvas point: C + s·(A·p + t − c), relative to rect.min.
            let cx = (rect.center().x - rect.min.x) as f64;
            let cy = (rect.center().y - rect.min.y) as f64;
            let vc = view.center;
            let through = |m: zigzag::geom::Affine| Cmd {
                key,
                materials: if realistic && fiber_detail > 0.0 { keys[k].materials.clone() } else { None },
                segs: n_segs,
                pts: n_pts,
                color: c,
                lin: [
                    (s * m[0]) as f32,
                    (s * m[1]) as f32,
                    (s * m[2]) as f32,
                    (s * m[3]) as f32,
                ],
                origin: [
                    (cx + s * (m[4] - vc.x)) as f32,
                    (cy + s * (m[5] - vc.y)) as f32,
                ],
            };
            // (A copy being dragged off: where it was as well, under it.)
            // Culling only affects GPU draw submission, not the player,
            // jumps, order or buffer residency. Test the copy separately.
            let visible = |m| keys[k].visible(view, rect, clip, m, pad);
            if moved && opt.copy && visible(zigzag::geom::IDENTITY) {
                cmds.push(through(zigzag::geom::IDENTITY));
            }
            if visible(m) {
                cmds.push(through(m));
            }
        }

        let draw = FrameDraw {
            cmds,
            // (The whole rect's size: the shaders map onto it. egui clamps a
            // callback's viewport to the screen, so a rect running off it
            // would draw squashed; the canvas's never does.)
            size: [rect.width(), rect.height()],
            ppp,
            // (Half a device pixel wider than nominal, as the painter's
            // feathered strokes are.)
            half: if lines {
                0.75 / ppp.max(0.5)
            } else {
                w / 2.0 + 0.5 / ppp.max(0.5)
            },
            shade: !lines && crate::canvas::shaded(detail, w),
            realistic,
            fiber_detail,
            point_r,
        };
        let shape = match &self.backend {
            Backend::Gl(state) => {
                let mut st = state.lock().ok()?;
                st.store.drop_unwanted(frame);
                for (key, blk) in wanted {
                    st.store.want(key, blk, frame);
                }
                for key in kept {
                    st.store.keep(key, frame);
                }
                drop(st);
                opengl::callback(state.clone(), rect, draw, frame)
            }
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(state) => {
                let mut st = state.lock().ok()?;
                st.store.drop_unwanted(frame);
                for (key, blk) in wanted {
                    st.store.want(key, blk, frame);
                }
                for key in kept {
                    st.store.keep(key, frame);
                }
                drop(st);
                webgpu::callback(state.clone(), rect, draw, frame)
            }
        };
        painter.add(shape);
        painter.extend(jumps);
        last
    }
}

/// Hash and bounds of the stitches, computed together once per generation.
fn block_info(blk: &zigzag::design::Block) -> BlockInfo {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // (Not its colour: that's given with each draw, so a thread changed
    // or another chart chosen draws the same buffers.)
    let mut bounds = Bounds::empty();
    blk.runs.len().hash(&mut h);
    for r in &blk.runs {
        r.pts.len().hash(&mut h);
        for p in &r.pts {
            p.x.to_bits().hash(&mut h);
            p.y.to_bits().hash(&mut h);
            bounds.add(*p);
        }
    }
    BlockInfo { key: h.finish(), bounds, materials: None }
}

/// A block's segments (a, b per segment, in sewing order) and its points.
fn block_data(blk: &zigzag::design::Block) -> (Vec<f32>, Vec<f32>) {
    let n: usize = blk.runs.iter().map(|r| r.pts.len()).sum();
    let mut segs = Vec::with_capacity(n * 4);
    let mut pts = Vec::with_capacity(n * 2);
    for r in &blk.runs {
        for s in r.pts.windows(2) {
            segs.extend_from_slice(&[s[0].x as f32, s[0].y as f32, s[1].x as f32, s[1].y as f32]);
        }
        for p in &r.pts {
            pts.extend_from_slice(&[p.x as f32, p.y as f32]);
        }
    }
    (segs, pts)
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns; the slice is
    // read, never written, for the upload.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

/// Measurements for comparing the renderers (`ZIGZAG_BENCH`, see
/// `crate::render_bench`): what was uploaded, and when stitches were
/// first drawn. Nearly free when no one reads them.
pub mod bench {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    static START: OnceLock<Instant> = OnceLock::new();
    static FIRST: OnceLock<Duration> = OnceLock::new();
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static UPLOAD_NS: AtomicU64 = AtomicU64::new(0);
    static PAINT_NS: AtomicU64 = AtomicU64::new(0);
    static GPU_NS: AtomicU64 = AtomicU64::new(0);
    static GPU_N: AtomicU64 = AtomicU64::new(0);

    /// Whether to time the stitches on the GPU (`ZIGZAG_GPU_TIME=1`): a
    /// copy of each frame's draws into a texture, timed.
    pub fn timing() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("ZIGZAG_GPU_TIME").is_some())
    }

    /// A timed copy of a frame's stitches took `took` on the GPU.
    pub(super) fn gpu_time(took: Duration) {
        GPU_NS.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
        GPU_N.fetch_add(1, Ordering::Relaxed);
    }

    /// The GPU times since the last call: their total and how many.
    pub fn take_gpu() -> (Duration, u64) {
        (
            Duration::from_nanos(GPU_NS.swap(0, Ordering::Relaxed)),
            GPU_N.swap(0, Ordering::Relaxed),
        )
    }

    /// The process started (first thing in `main`).
    pub fn start() {
        let _ = START.set(Instant::now());
    }

    /// How many times each frame's stitches are drawn
    /// (`ZIGZAG_GPU_REPEAT`, for the bench: makes the GPU's share of a
    /// frame the stitches').
    pub fn repeat() -> usize {
        static R: OnceLock<usize> = OnceLock::new();
        *R.get_or_init(|| {
            std::env::var("ZIGZAG_GPU_REPEAT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1usize)
                .max(1)
        })
    }

    pub(super) fn uploaded(bytes: usize, took: Duration) {
        BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
        UPLOAD_NS.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
    }

    /// A paint callback drew `n` segments, its CPU side taking `took`.
    pub(super) fn painted(n: u32, took: Duration) {
        PAINT_NS.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
        if n > 0
            && let Some(s) = START.get()
            && FIRST.set(s.elapsed()).is_ok()
            && std::env::var_os("ZIGZAG_BENCH").is_some()
        {
            eprintln!(
                "bench: first stitches drawn {:.0} ms after start",
                s.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    /// Bytes uploaded, time spent uploading, and time in the paint
    /// callbacks (CPU side, uploads included), since the last call.
    pub fn take() -> (u64, Duration, Duration) {
        (
            BYTES.swap(0, Ordering::Relaxed),
            Duration::from_nanos(UPLOAD_NS.swap(0, Ordering::Relaxed)),
            Duration::from_nanos(PAINT_NS.swap(0, Ordering::Relaxed)),
        )
    }

    pub fn since_start() -> Duration {
        START.get().map(|s| s.elapsed()).unwrap_or_default()
    }

    pub fn first_stitches() -> Option<Duration> {
        FIRST.get().copied()
    }
}

#[cfg(test)]
mod material_tests {
    use super::*;

    #[test]
    fn culling_keeps_transformed_and_edge_stitches() {
        let block = zigzag::design::Block {
            color: [0, 0, 0],
            runs: vec![zigzag::design::Run {
                pts: vec![P::new(-100., -20.), P::new(-90., 20.)],
                trim_before: false,
            }],
        };
        let info = block_info(&block);
        let view = View { center: P::new(0., 0.), scale: 10.0 };
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100., 100.));
        assert!(!info.visible(&view, rect, rect, zigzag::geom::IDENTITY, 3.0));
        let m = [1., 0., 0., 1., 38., 0.];
        assert!(info.visible(&view, rect, rect, m, 3.0), "thread fringe still visible");
        let m = [0., 1., -1., 0., 0., 95.];
        assert!(info.visible(&view, rect, rect, m, 3.0), "rotated block in view");
    }

    #[test]
    fn fiber_detail_is_independent_of_broad_lighting() {
        assert_eq!(thread_detail(1.0, 1.0), 0.0);
        assert_eq!(thread_detail(3.0, 1.0), 0.0);
        assert_eq!(thread_detail(4.0, 1.0), 0.0);
        assert_eq!(thread_detail(6.5, 1.0), 0.5);
        assert_eq!(thread_detail(9.0, 1.0), 1.0);
        assert_eq!(thread_detail(2.0, 2.0), 0.0);
    }

    #[test]
    fn compact_coverage_matches_the_interval() {
        // In the Thread view the minimum diameter is one logical point.
        // Include subpixel and short stitches in the pixel-space comparison.
        for half in [0.25_f32, 0.5, 1.0, 2.5, 10.0] {
            for i in -100..=100 {
                let x = i as f32 * 0.13;
                let exact = ((x + 0.5).min(half) - (x - 0.5).max(-half)).clamp(0.0, 1.0);
                let compact = ((half - x.abs() + 0.5).min(2.0 * half)).clamp(0.0, 1.0);
                assert!((exact - compact).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn mixed_material_ranges_follow_sewing_order_and_player_limit() {
        use zigzag::design::{Block, Run};
        let run = |n| Run { pts: vec![P::default(); n], trim_before: false };
        let block = Block { color: [0, 0, 0], runs: vec![run(6), run(3), run(2)] };
        let owners = vec![vec![(0, 0), (3, 1), (5, 0)], vec![(0, 1)]];
        let satin = HashSet::from([1]);
        let mut cmd = Cmd {
            key: 0, materials: material_spans(&block, &owners, &satin),
            segs: 8, pts: 11, color: [1.; 4], lin: [1., 0., 0., 1.], origin: [0.; 2],
        };
        assert_eq!(cmd.material_ranges(8).collect::<Vec<_>>(),
            vec![(0..2, false), (2..4, true), (4..5, false), (5..7, true), (7..8, false)]);
        assert_eq!(cmd.material_ranges(3).collect::<Vec<_>>(), vec![(0..2, false), (2..3, true)]);
        assert!(cmd.material_ranges(0).next().is_none());
        cmd.materials = None;
        assert_eq!(cmd.material_ranges(8).collect::<Vec<_>>(), vec![(0..8, false)]);
    }

    #[test]
    fn thread_material_has_complete_mip_chain() {
        let data = thread_material(false);
        let [mut w, mut h] = MATERIAL_SIZE;
        let mut size = 0;
        for _ in 0..MATERIAL_LEVELS {
            size += w * h * 2;
            w = (w/2).max(1);
            h = (h/2).max(1);
        }
        assert_eq!(data.len(), size as usize);
        let base = &data[..(MATERIAL_SIZE[0] * MATERIAL_SIZE[1] * 2) as usize];
        assert!(base.chunks_exact(2).any(|p| p[1] == 0));
        assert!(base.chunks_exact(2).any(|p| p[1] == 255));
        let satin = thread_material(true);
        assert_eq!(satin.len(), data.len());
        assert_ne!(satin, data);
    }

    #[test]
    fn fiber_detail_does_not_change_simple_shading() {
        let mut draw = FrameDraw {
            cmds: Vec::new(),
            size: [100.0, 100.0],
            ppp: 1.0,
            half: 2.0,
            shade: true,
            realistic: false,
            fiber_detail: 0.25,
            point_r: None,
        };
        assert_eq!(draw.detail_or_shade(), 1.0);
        assert_eq!(draw.lighting_or_aa(0.4), 0.4);
        draw.shade = false;
        assert_eq!(draw.detail_or_shade(), 0.0);
        draw.realistic = true;
        assert_eq!(draw.detail_or_shade(), 0.25);
    }
}
