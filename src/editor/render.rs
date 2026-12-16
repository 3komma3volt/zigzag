//! Drawing the canvas onto any wgpu surface, with no window toolkit: a
//! native app hands it its own device, queue and texture.
//!
//! The stitches are [`stitches::StitchRenderer`]'s, the studio's own wgpu
//! renderer. The overlay (what tools draw, the grid, needle points) is
//! [`OverlayRenderer`]'s: egui's wgpu renderer (`egui-wgpu` without egui),
//! fed the shapes [`Overlay::into_shapes`] gives, tessellated by epaint.
//! Both are the code the studio draws with on wgpu, so they look the same.

pub use egui_wgpu::wgpu;

pub mod stitches;

use super::overlay::Overlay;
use epaint::emath::{Pos2, Rect};
use epaint::text::{FontDefinitions, Fonts, TextOptions, ViewportKey};
use epaint::{ClippedShape, FontId, TessellationOptions, Tessellator, TextureId};

/// How many overlays one command encoder can take (see [`OverlayRenderer`]).
pub const SLOTS: usize = 4;

/// Draws overlays onto wgpu textures of one format. Keeps its fonts and
/// their glyph atlas from frame to frame: make one and reuse it.
///
/// Up to [`SLOTS`] overlays may be drawn into one command encoder (grid
/// lines under the stitches and tool marks over them, say): each draw has
/// buffers of its own, taken in turn, since what's written to a buffer
/// lands before anything in the encoder runs.
pub struct OverlayRenderer {
    fonts: Fonts,
    format: wgpu::TextureFormat,
    /// The draws' renderers, taken in turn (made as first needed).
    renderers: Vec<egui_wgpu::Renderer>,
    next: usize,
    max_texture_side: usize,
}

impl OverlayRenderer {
    /// For drawing onto `format` textures, in `fonts` (labels are in the
    /// proportional family).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, fonts: FontDefinitions) -> Self {
        let max_texture_side = device.limits().max_texture_dimension_2d as usize;
        OverlayRenderer {
            fonts: Fonts::new(Self::text_options(max_texture_side), fonts),
            format,
            renderers: vec![egui_wgpu::Renderer::new(
                device,
                format,
                egui_wgpu::RendererOptions::default(),
            )],
            next: 0,
            max_texture_side,
        }
    }

    fn text_options(max_texture_side: usize) -> TextOptions {
        TextOptions { max_texture_side, ..TextOptions::default() }
    }

    /// Draw `overlay` over what's on `target` (`size_in_pixels`, at
    /// `pixels_per_point`: overlays are in points), recorded into `encoder`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size_in_pixels: [u32; 2],
        pixels_per_point: f32,
        overlay: Overlay,
    ) {
        if overlay.is_empty()
            || size_in_pixels[0] == 0
            || size_in_pixels[1] == 0
            || !pixels_per_point.is_finite()
            || pixels_per_point <= 0.0
        {
            return;
        }
        self.fonts.begin_pass(Self::text_options(self.max_texture_side), ViewportKey::default());
        let shapes = {
            let mut fonts = self.fonts.with_pixels_per_point(pixels_per_point);
            overlay.into_shapes(|text, size, color| {
                fonts.layout_no_wrap(text, FontId::proportional(size), color)
            })
        };
        let screen = Rect::from_min_size(
            Pos2::ZERO,
            epaint::vec2(size_in_pixels[0] as f32, size_in_pixels[1] as f32) / pixels_per_point,
        );
        let clipped = shapes
            .into_iter()
            .map(|shape| ClippedShape {
                clip_rect: screen,
                shape,
                transform_after_tessellation: epaint::emath::TSTransform::IDENTITY,
            })
            .collect();
        if let Some(delta) = self.fonts.font_image_delta() {
            for r in &mut self.renderers {
                r.update_texture(device, queue, TextureId::default(), &delta);
            }
        }
        let atlas = self.fonts.texture_atlas();
        let primitives = Tessellator::new(
            pixels_per_point,
            TessellationOptions::default(),
            atlas.size(),
            atlas.prepared_discs(),
        )
        .tessellate_shapes(clipped);
        if primitives.is_empty() {
            return;
        }
        let slot = self.next;
        if slot >= self.renderers.len() {
            let mut r = egui_wgpu::Renderer::new(
                device,
                self.format,
                egui_wgpu::RendererOptions::default(),
            );
            let full = epaint::ImageDelta::full(
                atlas.image().clone(),
                epaint::TextureAtlas::texture_options(),
            );
            r.update_texture(device, queue, TextureId::default(), &full);
            self.renderers.push(r);
        }
        self.next = (slot + 1) % SLOTS;
        let renderer = &mut self.renderers[slot];
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels, pixels_per_point };
        // (No paint callbacks, so nothing else to submit.)
        let _ = renderer.update_buffers(device, queue, encoder, &primitives, &screen);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("zigzag_overlay"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        renderer.render(&mut pass, &primitives, &screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use epaint::{Color32, Stroke, Vec2};
    use epaint::emath::Align2;
    use crate::editor::overlay::Mark;

    /// A device with no window, or none on a machine with no GPU.
    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    /// `overlay` drawn on white, `w`×`h` pixels at 2 pixels a point, read
    /// back as RGBA rows.
    fn draw(overlay: Overlay, w: u32, h: u32) -> Option<Vec<[u8; 4]>> {
        let (device, queue) = device()?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        // A font of the repository's own (epaint's built-in ones may not
        // be compiled in).
        let mut fonts = FontDefinitions::empty();
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/fredoka.ttf")).ok()?;
        fonts.font_data.insert("f".into(), std::sync::Arc::new(epaint::text::FontData::from_owned(data)));
        fonts.families.insert(epaint::FontFamily::Proportional, vec!["f".into()]);
        let mut r = OverlayRenderer::new(&device, format, fonts);
        r.draw(&device, &queue, &mut encoder, &view, [w, h], 2.0, overlay);
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = buffer.slice(..).get_mapped_range().ok()?;
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let i = (y * row + x * 4) as usize;
                out.push([data[i], data[i + 1], data[i + 2], data[i + 3]]);
            }
        }
        Some(out)
    }

    #[test]
    fn draws_shapes_and_labels_on_a_texture() {
        let mut o = Overlay::default();
        o.line_segment([Pos2::new(10.0, 10.0), Pos2::new(90.0, 10.0)], Stroke::new(2.0, Color32::RED));
        o.circle_filled(Pos2::new(50.0, 40.0), 6.0, Color32::BLUE);
        o.marks.push(Mark::Label {
            at: Pos2::new(10.0, 60.0),
            anchor: Align2::LEFT_TOP,
            text: "12 mm".into(),
            size: 10.0,
            color: Color32::BLACK,
            fill: Color32::from_gray(200),
            pad: Vec2::new(6.0, 2.0),
            radius: 3.0,
            keep_in: None,
        });
        let (w, h) = (200, 180);
        let Some(px) = draw(o, w, h) else {
            eprintln!("no GPU here: overlay renderer not checked");
            return;
        };
        let at = |x: f32, y: f32| px[(y * 2.0) as usize * w as usize + (x * 2.0) as usize];
        assert_eq!(at(50.0, 10.0), [255, 0, 0, 255], "the red line");
        assert_eq!(at(50.0, 40.0), [0, 0, 255, 255], "the blue dot");
        assert_eq!(at(95.0, 30.0), [255, 255, 255, 255], "white between them");
        // The label's box, gray, with dark words in it.
        assert_eq!(at(11.0, 61.0), [200, 200, 200, 255], "the label's box");
        let dark = (0..30)
            .flat_map(|x| (0..12).map(move |y| (x, y)))
            .filter(|&(x, y)| at(13.0 + x as f32, 61.0 + y as f32)[0] < 100)
            .count();
        assert!(dark > 10, "the label's words ({dark} dark pixels)");
    }

    #[test]
    fn two_draws_on_one_encoder_both_show() {
        let Some((device, queue)) = device() else {
            eprintln!("no GPU here: multi-pass overlay renderer not checked");
            return;
        };
        let (w, h) = (200u32, 180u32);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        let mut fonts = FontDefinitions::empty();
        let Ok(data) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/fredoka.ttf")) else {
            return;
        };
        fonts.font_data.insert("f".into(), std::sync::Arc::new(epaint::text::FontData::from_owned(data)));
        fonts.families.insert(epaint::FontFamily::Proportional, vec!["f".into()]);
        let mut r = OverlayRenderer::new(&device, format, fonts);

        // Pass 1 (e.g. grid under stitches): a red line.
        let mut first = Overlay::default();
        first.line_segment([Pos2::new(10.0, 15.0), Pos2::new(90.0, 15.0)], Stroke::new(2.0, Color32::RED));
        r.draw(&device, &queue, &mut encoder, &view, [w, h], 2.0, first);

        // Degenerate / empty draws in between must be harmless no-ops.
        r.draw(&device, &queue, &mut encoder, &view, [w, h], 2.0, Overlay::default());
        r.draw(&device, &queue, &mut encoder, &view, [0, h], 2.0, Overlay::default());
        r.draw(&device, &queue, &mut encoder, &view, [w, h], 0.0, Overlay::default());

        // Pass 2 (e.g. tool marks and labels over stitches): a blue circle and a label.
        let mut second = Overlay::default();
        second.circle_filled(Pos2::new(50.0, 45.0), 6.0, Color32::BLUE);
        second.marks.push(Mark::Label {
            at: Pos2::new(10.0, 65.0),
            anchor: Align2::LEFT_TOP,
            text: "12 mm".into(),
            size: 10.0,
            color: Color32::BLACK,
            fill: Color32::from_gray(200),
            pad: Vec2::new(6.0, 2.0),
            radius: 3.0,
            keep_in: None,
        });
        r.draw(&device, &queue, &mut encoder, &view, [w, h], 2.0, second);

        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let at = |x: f32, y: f32| {
            let i = ((y * 2.0) as u32 * row + (x * 2.0) as u32 * 4) as usize;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        assert_eq!(at(50.0, 15.0), [255, 0, 0, 255], "pass 1's red line was not overwritten");
        assert_eq!(at(50.0, 45.0), [0, 0, 255, 255], "pass 2's blue dot");
        assert_eq!(at(11.0, 66.0), [200, 200, 200, 255], "pass 2's label box");
    }
}
