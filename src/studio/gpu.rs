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
//! What both renderers share (which blocks are on the GPU, what each
//! frame draws) is the core's: `zigzag::editor::stitches`. This module is
//! the window's side: the renderer chosen, and the paint callback each
//! frame. The drawing itself is [`opengl`] (glow, GLSL) or, with the
//! `wgpu` feature and `ZIGZAG_RENDERER=wgpu`, [`webgpu`] (wgpu, WGSL:
//! Metal, Vulkan, DX12), which has no OpenGL in it.
//!
//! The painter's [`crate::canvas::draw_design_cached`] remains for the
//! tests (no GPU there) and for a context without the needed GL.

mod opengl;
#[cfg(feature = "wgpu")]
mod webgpu;

use crate::canvas::{DrawOptions, View};
use eframe::egui::{self, Pos2, Rect};
use std::sync::{Arc, Mutex};
use zigzag::design::Design;
// (The renderers' `super::` names.)
#[allow(unused_imports)]
pub use zigzag::editor::stitches::{
    Cmd, FrameDraw, MATERIAL_LEVELS, MATERIAL_SIZE, Store, StitchFrames, StitchLook, bench, bytes,
    thread_material,
};

/// The GPU side of the stitch renderer: owned by the studio, shared with
/// each frame's paint callback.
pub struct StitchGpu {
    backend: Backend,
    /// Each design's blocks as the GPU knows them.
    frames: StitchFrames,
    /// The Realistic look was built (see [`StitchGpu::realistic`]).
    realistic: bool,
}

enum Backend {
    Gl(Arc<Mutex<opengl::GlState>>),
    #[cfg(feature = "wgpu")]
    Wgpu(Arc<Mutex<webgpu::StitchRenderer>>),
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
            webgpu::StitchRenderer::new(&rs.device, &rs.queue, rs.target_format)?,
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
            frames: StitchFrames::default(),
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
    /// applies): planned by the core (`StitchFrames::plan`), drawn by
    /// this GPU. `slot` tells designs apart (0: the document's plan, 1:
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
        let look = StitchLook {
            frame: painter.ctx().cumulative_frame_nr(),
            pixels_per_point: painter.ctx().pixels_per_point(),
            detail: crate::canvas::detail(painter.ctx()),
            clip: painter.clip_rect(),
            realistic: realistic_thread && self.realistic,
        };
        let plan = self.frames.plan(rect, view, d, opt, slot, generation, &look);
        let shape = match &self.backend {
            Backend::Gl(state) => {
                state.lock().ok()?.store.take(&plan, d);
                opengl::callback(state.clone(), rect, plan.draw, plan.frame)
            }
            #[cfg(feature = "wgpu")]
            Backend::Wgpu(state) => {
                state.lock().ok()?.store.take(&plan, d);
                webgpu::callback(state.clone(), rect, plan.draw, plan.frame)
            }
        };
        painter.add(shape);
        crate::canvas::paint_overlay(painter, plan.jumps);
        plan.last
    }
}

