//! Studio controls that can be built and tested without a window or a GPU.
#![cfg(feature = "gui-gl")]

pub mod canvas_input;
pub mod icons;
pub mod theme;
pub mod units;
pub mod widgets;

/// Draw what a tool recorded over the canvas (see `zigzag::editor::overlay`).
pub fn paint_overlay(painter: &egui::Painter, overlay: zigzag::editor::overlay::Overlay) {
    let shapes = overlay.into_shapes(|text, size, color| {
        painter.layout_no_wrap(text, egui::FontId::proportional(size), color)
    });
    painter.extend(shapes);
}
