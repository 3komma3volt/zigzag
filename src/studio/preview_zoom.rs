//! Zoom and pan the pictures in Trace and Font Explorer.
use crate::{icons::Icon, theme};
use eframe::egui::{self, Color32, Vec2};
use zigzag::i18n::tr;

const TOOL_SIZE: f32 = 30.;
const TOOL_INSET: f32 = 10.;

pub(crate) const INSET: f32 = TOOL_INSET + TOOL_SIZE / 2.;

/// Magnify the existing preview, independently of the sewing size.
#[derive(Default)]
pub(crate) struct PreviewZoom {
    /// Three steps double the size. Zero fits the whole picture.
    steps: u8,
    /// Offset from center as a fraction of the picture, so zooming and
    /// resizing keep the same detail in the middle.
    pan: Vec2,
}

impl PreviewZoom {
    const MAX_STEPS: u8 = 9;

    pub(crate) fn zoom_in(&mut self) {
        self.steps = (self.steps + 1).min(Self::MAX_STEPS);
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.steps > 0
    }

    pub(crate) fn image_rect(
        &mut self,
        ui: &egui::Ui,
        frame: egui::Rect,
        size: Vec2,
    ) -> egui::Rect {
        let fit = (frame.width() / size.x).min(frame.height() / size.y);
        if !self.is_zoomed() {
            self.pan = Vec2::ZERO;
            return egui::Rect::from_center_size(frame.center(), size * fit);
        }
        let size = size * fit * 2.0_f32.powf(f32::from(self.steps) / 3.);
        let drag = ui
            .interact(
                frame,
                ui.scope_id().with("preview-pan"),
                egui::Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::Grab);
        if drag.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            self.pan += drag.drag_delta() / size;
        }
        // Only pan along axes where some of the picture is out of view.
        let limit = (size - frame.size()).max(Vec2::ZERO) * 0.5 / size;
        self.pan = self.pan.clamp(-limit, limit);
        egui::Rect::from_center_size(frame.center() + self.pan * size, size)
    }
}

impl PreviewZoom {
    pub(crate) fn buttons(&mut self, ui: &egui::Ui, preview: egui::Rect) {
        let gap = egui::vec2(36., 0.);
        let right = preview.right_bottom() - Vec2::splat(INSET);
        let zoom = |at, name, icon, enabled| {
            let button = tool(ui, square(at), name, false, enabled);
            let color = if enabled {
                Color32::WHITE
            } else {
                Color32::from_white_alpha(100)
            };
            crate::icons::paint(ui.painter(), button.rect.shrink(6.), icon, color);
            enabled && button.clicked()
        };
        let steps = self.steps;
        if zoom(
            right,
            tr("Zoom In"),
            Icon::Plus,
            steps < PreviewZoom::MAX_STEPS,
        ) {
            self.zoom_in();
        }
        if zoom(right - gap, tr("Zoom Out"), Icon::Minus, steps > 0) {
            self.steps -= 1;
        }
        if steps > 0 && zoom(right - gap * 2., tr("Zoom to Fit"), Icon::ZoomFit, true) {
            *self = PreviewZoom::default();
        }
    }
}

pub(crate) fn square(at: egui::Pos2) -> egui::Rect {
    egui::Rect::from_center_size(at, Vec2::splat(TOOL_SIZE))
}

pub(crate) fn tool(
    ui: &egui::Ui,
    rect: egui::Rect,
    name: &str,
    accent: bool,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(name),
            egui::Sense::click_and_drag(),
        )
        .on_hover_text(name);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && enabled, name)
    });
    let fill = if accent {
        theme::pal_ui(ui).accent
    } else {
        Color32::from_black_alpha(if enabled && response.hovered() {
            213
        } else {
            155
        })
    };
    ui.painter().rect_filled(rect, 7., fill);
    ui.painter().rect_stroke(
        rect,
        7.,
        egui::Stroke::new(1., Color32::from_white_alpha(85)),
        egui::StrokeKind::Inside,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}
