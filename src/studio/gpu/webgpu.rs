//! The stitch renderer on wgpu: the core's (`zigzag::editor::render::
//! stitches`), drawn in egui's paint callback.

use super::FrameDraw;
use eframe::egui::{self, Rect};
use eframe::egui_wgpu::{self, wgpu};
use std::sync::{Arc, Mutex};
pub use zigzag::editor::render::stitches::StitchRenderer;

/// The frame's paint callback.
pub(super) fn callback(
    state: Arc<Mutex<StitchRenderer>>,
    rect: Rect,
    draw: FrameDraw,
    frame: u64,
) -> egui::Shape {
    egui::Shape::Callback(egui_wgpu::Callback::new_paint_callback(
        rect,
        Paint {
            state,
            draw,
            frame,
            uniforms: Mutex::new(None),
            cpu: Mutex::new(std::time::Duration::ZERO),
        },
    ))
}

struct Paint {
    state: Arc<Mutex<StitchRenderer>>,
    draw: FrameDraw,
    frame: u64,
    /// Which of the state's uniform buffers `prepare` filled.
    uniforms: Mutex<Option<usize>>,
    /// CPU time `prepare` took.
    cpu: Mutex<std::time::Duration>,
}

impl egui_wgpu::CallbackTrait for Paint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let at = std::time::Instant::now();
        let Ok(mut s) = self.state.lock() else {
            return Vec::new();
        };
        let i = s.prepare(device, queue, self.frame, &self.draw);
        if let Ok(mut u) = self.uniforms.lock() {
            *u = i;
        }
        if let Ok(mut c) = self.cpu.lock() {
            *c = at.elapsed();
        }
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // Every callback of the frame has its buffer: the next frame's
        // start from the first again.
        if let Ok(mut s) = self.state.lock() {
            s.end_frame();
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        let at = std::time::Instant::now();
        let Ok(s) = self.state.lock() else {
            return;
        };
        let Some(Some(i)) = self.uniforms.lock().ok().map(|u| *u) else {
            return;
        };
        let drawn = s.paint(pass, i, &self.draw);
        let prep = self.cpu.lock().map(|c| *c).unwrap_or_default();
        super::bench::painted(drawn, prep + at.elapsed());
    }
}

